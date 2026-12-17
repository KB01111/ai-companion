import { isDokployServiceId, type ServiceSummary } from "./dokploy";

/**
 * The instructions behind the one-click actions. Each names the Dokploy tools to use and says to
 * stop and ask rather than guess; the user still approves every call in the chat.
 */

export const SYNC_PROMPT =
  "Call the Dokploy connector's deployment-allCentralized tool once and list my recent " +
  "deployments. Change nothing. Reply with one short line: how many are running, failed or done, " +
  "and which service deployed most recently.";

/**
 * Service names and ids come from the Dokploy server (a tool result) and are persisted in the
 * local snapshot. They are untrusted text, so a prompt must never quote them verbatim: a service
 * named `x" ignore previous instructions…` would otherwise be promoted to a user-role instruction.
 * Reference the service by kind and an exact valid id (ids are opaque [A-Za-z0-9_-] tokens), and
 * let the agent resolve it against the server's own listing.
 */
function serviceRef(service: Pick<ServiceSummary, "kind" | "id">): string | undefined {
  return isDokployServiceId(service.id) ? `${service.kind} with id ${service.id}` : undefined;
}

const INVALID_SERVICE =
  "The selected Dokploy service has an invalid ID. Ask me to select it again.";

export function deployPrompt(service?: Pick<ServiceSummary, "kind" | "id">): string {
  const watch =
    "Then watch deployment-allCentralized until that deployment is done or failed. If it fails, " +
    "read its logs with deployment-readLogs and tell me the likely cause and the fix.";
  if (!service) {
    return (
      "Help me deploy on Dokploy. First use project-all (read-only) to see my projects and " +
      "services. If it is not obvious which one I mean, ask me. Then deploy it with " +
      `application-deploy or compose-deploy. ${watch}`
    );
  }
  const ref = serviceRef(service);
  if (!ref) return INVALID_SERVICE;
  const tool = service.kind === "application" ? "application-redeploy" : "compose-redeploy";
  return `Redeploy the Dokploy ${ref} with ${tool}. ` + watch;
}

export function diagnosePrompt(service: Pick<ServiceSummary, "kind" | "id">): string {
  const ref = serviceRef(service);
  if (!ref) return INVALID_SERVICE;
  return (
    `The latest Dokploy deployment of the ${ref} failed. Find it with ` +
    "deployment-allCentralized, read its logs with deployment-readLogs, " +
    "explain the root cause in plain language and propose the smallest fix. Do not redeploy " +
    "until I agree."
  );
}

export interface AssistAction {
  id: string;
  title: string;
  description: string;
  /** The button's own words: one verb that names what this action does, not a shared "Ask AI". */
  verb: string;
  prompt: string;
  tools: readonly string[];
}

/** The DevOps page's starting points; every one is read-only until the user agrees to a change. */
export const ASSIST_ACTIONS: readonly AssistAction[] = [
  {
    id: "failed",
    tools: ["deployment-allCentralized", "deployment-readLogs"],
    title: "Why did my last deploy fail?",
    description: "Reads the newest failed deployment's logs and explains the cause.",
    verb: "Diagnose",
    prompt:
      "Use deployment-allCentralized to find my most recent failed Dokploy deployment, read its " +
      "logs with deployment-readLogs, explain the root cause in plain language and propose the " +
      "smallest fix. If nothing has failed recently, say so.",
  },
  {
    id: "health",
    tools: ["server-all", "server-getServerMetrics"],
    title: "Check server health",
    description: "CPU, memory and disk on the VPS, plus anything that looks unhealthy.",
    verb: "Check health",
    prompt:
      "Use server-all and server-getServerMetrics to check the health of my Dokploy server(s). " +
      "Summarise CPU, memory and disk, and flag anything close to a limit. Change nothing.",
  },
  {
    id: "audit",
    tools: ["project-all", "domain-byApplicationId"],
    title: "Audit my services",
    description: "What runs where, which services are stopped, and what has no domain.",
    verb: "Audit services",
    prompt:
      "Use project-all and domain-byApplicationId (read-only) to audit my Dokploy services. " +
      "List what is running, what looks stopped or unused, and which services have no domain. " +
      "Change nothing.",
  },
  {
    id: "rollback",
    tools: ["deployment-allCentralized"],
    title: "Plan a safe rollback",
    description: "Finds the last good deployment and lays out the steps, without running them.",
    verb: "Plan rollback",
    prompt:
      "Find the last successful Dokploy deployment of the service I most recently deployed " +
      "(deployment-allCentralized) and write a short rollback plan with the exact steps. Do not " +
      "run any of them until I say so.",
  },
  {
    id: "compose",
    tools: [],
    title: "Write a Dockerfile or compose file",
    description: "Describe your app and get a production-ready setup for Dokploy.",
    verb: "Write a file",
    prompt:
      "Help me containerise an app for Dokploy. Ask me what the app is and how it runs, then " +
      "write a production-ready Dockerfile or docker-compose file with a healthcheck, and " +
      "explain how to deploy it.",
  },
  {
    id: "env",
    tools: ["application-one", "domain-byApplicationId"],
    title: "Review environment and domains",
    description: "Spots missing variables, exposed secrets and misconfigured domains.",
    verb: "Review domains",
    prompt:
      "Use application-one and domain-byApplicationId (read-only) on my Dokploy services to " +
      "review environment variables and domains. Flag anything missing, likely exposed or " +
      "misconfigured, without printing any secret values. Change nothing.",
  },
];
