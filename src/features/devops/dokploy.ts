import type { ConnectorView } from "@/bindings";

/**
 * What the app knows about a Dokploy server. It never talks to Dokploy itself: the server's MCP
 * connector is called by the agent (every call approved by the user), and this module reads the
 * tool results back out of the conversation.
 */

export type DeploymentStatus = "running" | "queued" | "done" | "error" | "cancelled";

export interface DeploymentRecord {
  id: string;
  title: string;
  status: DeploymentStatus;
  /** ISO timestamp the deployment was created. */
  createdAt: string;
  finishedAt: string | undefined;
  error: string | undefined;
  /** The application or compose stack the deployment belongs to. */
  target: { kind: "application" | "compose"; id: string; name: string };
}

/** The MCP tool names (as Dokploy's server spells them) the page reads or relies on. */
export const DEPLOYMENT_LIST_TOOLS = ["deployment-allCentralized"] as const;
export const DEPLOY_TOOLS = [
  "application-deploy",
  "application-redeploy",
  "compose-deploy",
  "compose-redeploy",
] as const;
/** A connector counts as Dokploy when it offers the deploy tool and the deployment listing. */
const SIGNATURE_TOOLS = ["application-deploy", "deployment-allCentralized"] as const;

/** Integration tools are namespaced by connector ("server__tool"); match on the native tail. */
export function isTool(toolName: string, native: string): boolean {
  return toolName === native || toolName.endsWith(`__${native}`) || toolName.endsWith(`.${native}`);
}

export function isOneOf(toolName: string, natives: readonly string[]): boolean {
  return natives.some((native) => isTool(toolName, native));
}

/** The connector that fronts a Dokploy server, if one is set up and switched on. */
export function findDokployConnector(views: readonly ConnectorView[]): ConnectorView | undefined {
  return views.find(
    ({ config }) =>
      config.enabled &&
      // The backend only exposes tools the user left enabled, so a disabled signature tool
      // must not light the pages up ready to launch a task that cannot run.
      SIGNATURE_TOOLS.every((native) =>
        config.tools.some((tool) => tool.nativeName === native && tool.enabled),
      ),
  );
}

/** A Dokploy-looking connector the user has begun adding but not yet discovered tools for. */
export function findPendingDokployConnector(
  views: readonly ConnectorView[],
): ConnectorView | undefined {
  return views.find(
    ({ config }) => config.enabled && /dokploy/i.test(config.title) && config.tools.length === 0,
  );
}

function record(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined;
}

function text(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value : undefined;
}

/**
 * Unwraps whatever a connector returned: the array itself, `{ data }`, a JSON string, or MCP
 * `content` blocks carrying JSON text.
 */
function unwrap(value: unknown, depth = 0): unknown {
  if (depth > 4) return undefined;
  if (typeof value === "string") {
    try {
      return unwrap(JSON.parse(value) as unknown, depth + 1);
    } catch {
      return undefined;
    }
  }
  if (Array.isArray(value)) {
    // MCP content blocks: [{ type: "text", text: "<json>" }].
    const blocks = value.map(record);
    if (value.length > 0 && blocks.every((block) => block?.type === "text")) {
      return unwrap(blocks[0]?.text, depth + 1);
    }
    return value;
  }
  const object = record(value);
  if (!object) return undefined;
  if ("data" in object) return unwrap(object.data, depth + 1);
  if ("content" in object) return unwrap(object.content, depth + 1);
  if ("result" in object) return unwrap(object.result, depth + 1);
  return undefined;
}

const STATUSES: Readonly<Record<string, DeploymentStatus>> = {
  running: "running",
  queued: "queued",
  idle: "queued",
  done: "done",
  error: "error",
  cancelled: "cancelled",
};

function parseOne(value: unknown): DeploymentRecord | undefined {
  const item = record(value);
  if (!item) return undefined;
  const id = text(item.deploymentId);
  const createdAt = text(item.createdAt);
  const status = STATUSES[text(item.status) ?? ""];
  if (!id || !createdAt || !status) return undefined;
  const application = record(item.application);
  const compose = record(item.compose);
  const owner = application ?? compose;
  const targetId = text(application?.applicationId) ?? text(compose?.composeId);
  return {
    id,
    title: text(item.title) ?? "Deployment",
    status,
    createdAt,
    finishedAt: text(item.finishedAt),
    error: text(item.errorMessage),
    target: {
      kind: application ? "application" : "compose",
      id: targetId ?? text(item.applicationId) ?? text(item.composeId) ?? id,
      name: text(owner?.name) ?? text(owner?.appName) ?? "Unknown service",
    },
  };
}

/**
 * Whether a result unwraps to a deployment list at all — including an empty one. Lets callers
 * tell "the server says there are no deployments" (stale rows should clear) from "unrecognised
 * shape" (keep the last good listing).
 */
export function isDeploymentList(result: unknown): boolean {
  return Array.isArray(unwrap(result));
}

/** Reads a `deployment-allCentralized` result; anything unrecognised yields nothing. */
export function parseDeployments(result: unknown): DeploymentRecord[] {
  const list = unwrap(result);
  if (!Array.isArray(list)) return [];
  return list
    .flatMap((item) => parseOne(item) ?? [])
    .sort((a, b) => Date.parse(b.createdAt) - Date.parse(a.createdAt));
}

export interface ServiceSummary {
  key: string;
  name: string;
  kind: "application" | "compose";
  id: string;
  latest: DeploymentRecord;
  total: number;
  failed: number;
}

/** One row per service, led by its newest deployment. */
export function summarizeServices(deployments: readonly DeploymentRecord[]): ServiceSummary[] {
  const services = new Map<string, ServiceSummary>();
  for (const deployment of deployments) {
    const key = `${deployment.target.kind}:${deployment.target.id}`;
    const existing = services.get(key);
    if (existing) {
      existing.total += 1;
      if (deployment.status === "error") existing.failed += 1;
    } else {
      services.set(key, {
        key,
        name: deployment.target.name,
        kind: deployment.target.kind,
        id: deployment.target.id,
        latest: deployment,
        total: 1,
        failed: deployment.status === "error" ? 1 : 0,
      });
    }
  }
  return [...services.values()].sort(
    (a, b) => Date.parse(b.latest.createdAt) - Date.parse(a.latest.createdAt),
  );
}
