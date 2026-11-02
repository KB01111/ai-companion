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

const toolKey = (id: string, messageId?: string) => (messageId ? `${messageId}:${id}` : id);

export function awaitApproval(approval: ApprovalRequiredValue, messageId?: string): void {
  const key = toolKey(approval.toolCallId, messageId);
  const current = toolLiveStore.get()[key];
  if (current?.phase === "awaiting-approval" && current.approval.approvalId === approval.approvalId)
    return;
  patch(key, { phase: "awaiting-approval", approval, deciding: false });
}

export function markRunning(toolCallId: string, messageId?: string): void {
  patch(toolKey(toolCallId, messageId), { phase: "running" });
}

export function markFailed(failure: ToolFailedValue, messageId?: string): void {
  patch(toolKey(failure.toolCallId, messageId), { phase: "failed", failure });
}

export function forgetTools(toolCallIds: readonly string[], messageId?: string): void {
  if (toolCallIds.length === 0) return;
  toolLiveStore.update((all) => {
    const next = { ...all };
    for (const id of toolCallIds) delete next[toolKey(id, messageId)];
    return next;
  });
}

/** Relay the user's decision. The backend validates it against what was displayed. */
export async function decide(
  toolCallId: string,
  decision: Decision,
  messageId?: string,
): Promise<void> {
  const key = toolKey(toolCallId, messageId);
  const live = toolLiveStore.get()[key];
  if (live?.phase !== "awaiting-approval" || live.deciding) return;
  patch(key, { ...live, deciding: true, error: undefined });
  try {
    await api.resolveApproval(
      live.approval.approvalId,
      toolCallId,
      live.approval.paramsHash,
      decision,
    );
    // The backend now continues the run; the next event (started/failed) moves the phase on.
  } catch (error) {
    const current = toolLiveStore.get()[key];
    if (
      current?.phase === "awaiting-approval" &&
      current.approval.approvalId === live.approval.approvalId
    )
      patch(key, { ...live, deciding: false, error: errorMessage(error) });
  }
}

/** Whether any tool call is waiting for the user's decision. */
export function useApprovalPending(): boolean {
  return useStoreSelector(toolLiveStore, (all) =>
    Object.values(all).some((t) => t.phase === "awaiting-approval"),
  );
}

export function useToolLive(toolCallId: string, messageId?: string): ToolLive | undefined {
  return useStoreSelector(toolLiveStore, (all) => all[toolKey(toolCallId, messageId)]);
}
