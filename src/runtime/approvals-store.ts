import type { Decision } from "@/bindings";
import type { ApprovalRequiredValue, ToolFailedValue } from "@/copilot/ag-ui";
import { Store, useStoreSelector } from "@/lib/store";
import { api, errorMessage } from "@/lib/tauri";

/**
 * Live, per-tool-call state that is not part of the message content: whether the backend is
 * waiting for the user, whether the tool is executing, and why it failed. Keyed by tool call id.
 *
 * The decision itself is made by the Rust backend. This store only remembers what the UI was told
 * and relays the user's click, bound to the exact approval id and parameter hash it displayed.
 */
export type ToolLive =
  | {
      phase: "awaiting-approval";
      approval: ApprovalRequiredValue;
      deciding: boolean;
      error?: string;
    }
  | { phase: "running" }
  | { phase: "failed"; failure: ToolFailedValue };

export const toolLiveStore = new Store<Readonly<Record<string, ToolLive>>>({});

function patch(toolCallId: string, next: ToolLive | undefined): void {
  toolLiveStore.update((all) => {
    if (next === undefined) {
      const { [toolCallId]: _gone, ...rest } = all;
      return rest;
    }
    return { ...all, [toolCallId]: next };
  });
}

export function awaitApproval(approval: ApprovalRequiredValue): void {
  patch(approval.toolCallId, { phase: "awaiting-approval", approval, deciding: false });
}

export function markRunning(toolCallId: string): void {
  patch(toolCallId, { phase: "running" });
}

export function markFailed(failure: ToolFailedValue): void {
  patch(failure.toolCallId, { phase: "failed", failure });
}

export function forgetTools(toolCallIds: readonly string[]): void {
  if (toolCallIds.length === 0) return;
  toolLiveStore.update((all) => {
    const next = { ...all };
    for (const id of toolCallIds) delete next[id];
    return next;
  });
}

/** Relay the user's decision. The backend validates it against what was displayed. */
export async function decide(toolCallId: string, decision: Decision): Promise<void> {
  const live = toolLiveStore.get()[toolCallId];
  if (live?.phase !== "awaiting-approval" || live.deciding) return;
  patch(toolCallId, { ...live, deciding: true, error: undefined });
  try {
    await api.resolveApproval(
      live.approval.approvalId,
      toolCallId,
      live.approval.paramsHash,
      decision,
    );
    // The backend now continues the run; the next event (started/failed) moves the phase on.
  } catch (error) {
    patch(toolCallId, { ...live, deciding: false, error: errorMessage(error) });
  }
}

/** Whether any tool call is waiting for the user's decision. */
export function useApprovalPending(): boolean {
  return useStoreSelector(toolLiveStore, (all) =>
    Object.values(all).some((t) => t.phase === "awaiting-approval"),
  );
}

export function useToolLive(toolCallId: string): ToolLive | undefined {
  return useStoreSelector(toolLiveStore, (all) => all[toolCallId]);
}
