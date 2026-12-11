import { useAui, useAuiState } from "@assistant-ui/react";
import { useCallback, useEffect } from "react";

import { notify } from "@/features/notices/notice-store";
import { errorMessage } from "@/lib/tauri";
import { closeSettings } from "@/features/window-controls/window-state";

import type { DeployCall } from "./deploy-run";
import {
  DEPLOYMENT_LIST_TOOLS,
  DEPLOY_TOOLS,
  isDeploymentList,
  isOneOf,
  parseDeployments,
} from "./dokploy";
import { recordDeployments, setDevopsTask, type DevopsTask } from "./devops-store";

interface ToolPart {
  type: string;
  toolName?: string;
  result?: unknown;
  isError?: boolean;
}

/** The tool-call parts of the conversation, newest message first. */
function* toolParts(messages: readonly { content: readonly unknown[] }[]): Generator<ToolPart> {
  for (let m = messages.length - 1; m >= 0; m -= 1) {
    const content = messages[m]?.content ?? [];
    for (let p = content.length - 1; p >= 0; p -= 1) {
      const part = content[p] as ToolPart;
      if (part.type === "tool-call" && typeof part.toolName === "string") yield part;
    }
  }
}

/** How the newest Dokploy deploy call in this conversation went. */
export function useDeployCall(): DeployCall {
  return useAuiState((s): DeployCall => {
    for (const part of toolParts(s.thread.messages)) {
      if (!part.toolName || !isOneOf(part.toolName, DEPLOY_TOOLS)) continue;
      if (part.result === undefined) return "pending";
      return part.isError ? "failed" : "ok";
    }
    return "none";
  });
}

/** The newest deployment listing the agent has read in this conversation, as the raw result. */
function useLatestListing(): unknown {
  return useAuiState((s): unknown => {
    for (const part of toolParts(s.thread.messages)) {
      if (
        part.toolName &&
        isOneOf(part.toolName, DEPLOYMENT_LIST_TOOLS) &&
        part.result !== undefined &&
        !part.isError
      )
        return part.result;
    }
    return undefined;
  });
}

/**
 * A leaf mounted with the thread: whenever the agent reads Dokploy's deployments (from a page's
 * button or a plain chat message), the Deployments page picks the listing up. Renders nothing.
 */
export function DevopsSync() {
  const listing = useLatestListing();
  useEffect(() => {
    if (listing === undefined) return;
    // A recognised empty list clears stale rows; an unrecognised shape keeps the last good one.
    if (isDeploymentList(listing)) recordDeployments(parseDeployments(listing));
  }, [listing]);
  return null;
}

/** Starts an agent task in a fresh conversation, so a page's button never edits an old thread. */
export function useDevopsLaunch(): {
  launch: (task: Omit<DevopsTask, "startedAt">, prompt: string) => void;
  busy: boolean;
} {
  const aui = useAui();
  const busy = useAuiState((s) => s.thread.isRunning);
  const launch = useCallback(
    (task: Omit<DevopsTask, "startedAt">, prompt: string) => {
      closeSettings();
      setDevopsTask({ ...task, startedAt: Date.now() });
      void Promise.resolve(aui.threads().switchToNewThread())
        .then(() => aui.thread().append(prompt))
        .catch((error: unknown) => {
          setDevopsTask(undefined);
          notify("error", errorMessage(error));
        });
    },
    [aui],
  );
  return { launch, busy };
}
