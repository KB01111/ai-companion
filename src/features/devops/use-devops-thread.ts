import { useAui, useAuiState } from "@assistant-ui/react";
import { useCallback, useEffect, useMemo } from "react";

import type { Connector } from "@/bindings";
import { notify } from "@/features/notices/notice-store";
import { errorMessage } from "@/lib/tauri";
import { closeSettings } from "@/features/window-controls/window-state";

import type { DeployCall } from "./deploy-run";
import {
  DEPLOYMENT_LIST_TOOLS,
  DEPLOY_TOOLS,
  isDeploymentList,
  isDokployCall,
  parseDeployments,
} from "./dokploy";
import { devopsStore, recordDeployments, setDevopsTask, type DevopsTask } from "./devops-store";
import { useDokployConnection, useDokployPolling } from "./use-dokploy-connection";

interface ToolPart {
  type: string;
  toolName?: string;
  result?: unknown;
  isError?: boolean;
  args?: { title?: unknown; applicationId?: unknown; composeId?: unknown };
}

/** The tool-call parts of the conversation, newest message first. */
function* toolParts(
  messages: readonly { content: readonly unknown[]; createdAt: Date }[],
): Generator<{ part: ToolPart; createdAt: Date }> {
  for (let m = messages.length - 1; m >= 0; m -= 1) {
    const message = messages[m]!;
    const content = message.content;
    for (let p = content.length - 1; p >= 0; p -= 1) {
      const part = content[p] as ToolPart;
      if (part.type === "tool-call" && typeof part.toolName === "string") {
        yield { part, createdAt: message.createdAt };
      }
    }
  }
}

/** How the newest Dokploy deploy call in this conversation went. */
export function useDeployCall(
  connector: Connector | undefined,
  task: DevopsTask | undefined,
): DeployCall {
  return useAuiState((s): DeployCall => {
    if (!connector || !task?.deploymentTitle || s.threadListItem.id !== task.threadId)
      return "none";
    for (const { part } of toolParts(s.thread.messages)) {
      if (!part.toolName || !isDokployCall(connector, part.toolName, DEPLOY_TOOLS)) continue;
      if (part.args?.title !== task.deploymentTitle) continue;
      if (task.target && part.args[`${task.target.kind}Id`] !== task.target.id) continue;
      if (part.isError) return "failed";
      return part.result === undefined ? "pending" : "ok";
    }
    return "none";
  });
}

/** The newest successful listing in the selected transcript and its original timestamp. */
function useLatestListing(connector: Connector | undefined) {
  const messages = useAuiState((s) => s.thread.messages);
  return useMemo(() => {
    if (!connector) return undefined;
    for (const { part, createdAt } of toolParts(messages)) {
      if (
        part.toolName &&
        isDokployCall(connector, part.toolName, DEPLOYMENT_LIST_TOOLS) &&
        part.result !== undefined &&
        !part.isError &&
        isDeploymentList(part.result)
      ) {
        return { deployments: parseDeployments(part.result), observedAt: createdAt.getTime() };
      }
    }
    return undefined;
  }, [connector, messages]);
}

/**
 * A leaf mounted with the thread: whenever the agent reads Dokploy's deployments (from a page's
 * button or a plain chat message), the Deployments page picks the listing up. Renders nothing.
 */
export function DevopsSync() {
  useDokployPolling();
  const { connection } = useDokployConnection();
  const connector = connection.state === "ready" ? connection.connector : undefined;
  const listing = useLatestListing(connector);
  const connectorId = connector?.id;
  useEffect(() => {
    if (!connectorId || listing === undefined) return;
    recordDeployments(connectorId, listing.deployments, listing.observedAt);
  }, [connectorId, listing]);
  return null;
}

/** Starts an agent task in a fresh conversation, so a page's button never edits an old thread. */
type TaskRequest = Omit<DevopsTask, "startedAt" | "threadId" | "deploymentTitle">;
let launching = false;

export function useDevopsLaunch(): {
  launch: (task: TaskRequest, prompt: string) => void;
  busy: boolean;
} {
  const aui = useAui();
  const busy = useAuiState((s) => s.thread.isRunning);
  const { connection } = useDokployConnection();
  const connectorId = connection.state === "ready" ? connection.connector.id : undefined;
  const launch = useCallback(
    (task: TaskRequest, prompt: string) => {
      if (launching || aui.thread().getState().isRunning) return;
      launching = true;
      closeSettings();
      const startedAt = Date.now();
      const previousTask = devopsStore.get().task;
      void Promise.resolve()
        .then(() => aui.threads().switchToNewThread())
        .then(() => {
          const item = aui.threadListItem().getState();
          if (item.remoteId || aui.thread().getState().messages.length > 0) {
            throw new Error("The new DevOps chat was interrupted. Try starting the task again.");
          }
          const deploymentTitle =
            task.kind === "deploy" ? `Helios ${crypto.randomUUID()}` : undefined;
          setDevopsTask({ ...task, startedAt, threadId: item.id, deploymentTitle });
          const instructions = [prompt];
          const connectorPrefix = connectorId?.replaceAll("-", "");
          if (connectorPrefix && /^[0-9a-f]{32}$/.test(connectorPrefix)) {
            instructions.push(
              `For Dokploy calls, use only tools whose IDs begin with mcp_${connectorPrefix}_.`,
            );
          }
          if (deploymentTitle) {
            instructions.push(
              `Set the deploy or redeploy tool's title to exactly "${deploymentTitle}" so I can follow this deployment.`,
            );
          }
          aui.thread().append(instructions.join(" "));
        })
        .catch((error: unknown) => {
          setDevopsTask(previousTask);
          notify("error", errorMessage(error));
        })
        .finally(() => {
          launching = false;
        });
    },
    [aui, connectorId],
  );
  return { launch, busy };
}
