import { useEffect } from "react";
import { events, type ActiveRunSnapshot } from "@/bindings";
import { Store, useStoreSelector } from "@/lib/store";
import { api, hasNativeBackend } from "@/lib/tauri";
import { nativeEventWindow, windowRole } from "@/features/window-controls/window-role";
import { visibilityStore } from "@/features/window-controls/window-state";
import { awaitApproval, forgetTools, markRunning } from "./approvals-store";
import { contextNotices, runtimeProgress } from "./context-notices";
import { RunAttachment } from "./run-observation";
import { closedTemporaryChats } from "./temporary-lifecycle";

export const conversationRuns = new Store<Readonly<Record<string, ActiveRunSnapshot | null>>>({});
export const localRunIds = new Store<ReadonlySet<string>>(new Set());
const attachments = new Map<
  string,
  { refs: number; observer: RunAttachment; cleanup: () => void }
>();
closedTemporaryChats.subscribe(() => {
  for (const id of closedTemporaryChats.get()) {
    const run = conversationRuns.get()[id];
    if (run) {
      forgetTools(
        run.parts.flatMap((p) => (p.type === "tool-call" ? [p.toolCallId] : [])),
        run.assistantMessageId,
      );
      localRunIds.update((ids) => new Set([...ids].filter((r) => r !== run.runId)));
    }
    disposeObservation(id);
    conversationRuns.update((all) =>
      Object.fromEntries(Object.entries(all).filter(([key]) => key !== id)),
    );
    contextNotices.update((all) =>
      Object.fromEntries(Object.entries(all).filter(([key]) => key !== id)),
    );
    runtimeProgress.update((all) =>
      Object.fromEntries(Object.entries(all).filter(([key]) => key !== id)),
    );
  }
});

/** Return display ownership only after this terminal run's saved/retained history was imported. */
export function releaseReconciledRun(id: string, runId: string): void {
  conversationRuns.update((all) => {
    if (all[id]?.runId !== runId || !all[id]?.terminal) return all;
    const { [id]: _finished, ...rest } = all;
    return rest;
  });
}

function publish(id: string, next: ActiveRunSnapshot | null) {
  if (closedTemporaryChats.get().has(id)) return;
  const previous = conversationRuns.get()[id];
  for (const approval of previous?.approvals ?? []) {
    if (
      approval.type === "tool.approval_required" &&
      !next?.approvals.some(
        (a) => a.type === "tool.approval_required" && a.approvalId === approval.approvalId,
      )
    )
      markRunning(approval.toolCallId, previous?.assistantMessageId);
  }
  for (const approval of next?.approvals ?? [])
    if (approval.type === "tool.approval_required") {
      if (
        !previous?.approvals.some(
          (a) => a.type === "tool.approval_required" && a.approvalId === approval.approvalId,
        )
      )
        awaitApproval(approval, next?.assistantMessageId);
    }
  if (!next || next.terminal || next.runId !== previous?.runId)
    forgetTools(
      (previous?.parts ?? []).flatMap((p) => (p.type === "tool-call" ? [p.toolCallId] : [])),
      previous?.assistantMessageId,
    );
  if (next?.context?.type === "context.updated")
    contextNotices.update((all) => ({
      ...all,
      [id]: next.context as Extract<
        NonNullable<ActiveRunSnapshot["context"]>,
        { type: "context.updated" }
      >,
    }));
  conversationRuns.update((all) => ({ ...all, [id]: next }));
  runtimeProgress.update((all) => ({ ...all, [id]: next?.runtime ?? null }));
  const entry = attachments.get(id);
  if (entry && entry.refs === 0 && (!next || next.terminal)) disposeObservation(id);
}

function retainConversationObservation(id: string): () => void {
  const existing = attachments.get(id);
  if (existing) {
    existing.refs++;
    return () => release(id);
  }
  const observer = new RunAttachment(
    () => api.activeRunSnapshot(id),
    (snapshot) => publish(id, snapshot),
  );
  const refresh = () => {
    void observer.refresh().catch(() => undefined);
  };
  const unsubscribe = visibilityStore.subscribe(() => {
    if (visibilityStore.get()) refresh();
  });
  window.addEventListener("online", refresh);
  attachments.set(id, {
    refs: 1,
    observer,
    cleanup: () => {
      unsubscribe();
      window.removeEventListener("online", refresh);
    },
  });
  void observer
    .start(async (receive) =>
      events.agentObservation(nativeEventWindow()).listen(({ payload }) => {
        if (payload.event.conversationId === id) receive(payload);
      }),
    )
    .catch(() => undefined);
  return () => release(id);
}

function release(id: string) {
  const entry = attachments.get(id);
  if (!entry || --entry.refs > 0) return;
  const snapshot = conversationRuns.get()[id];
  // Finish observing a background run so approvals cannot remain stale after navigation.
  if (snapshot && !snapshot.terminal) return;
  disposeObservation(id);
}

function disposeObservation(id: string) {
  const entry = attachments.get(id);
  if (!entry) return;
  entry.observer.dispose();
  entry.cleanup();
  attachments.delete(id);
  conversationRuns.update((all) => {
    const { [id]: _removed, ...rest } = all;
    return rest;
  });
}

/** Shared ownership state; each native window keeps its own original runtime and draft. */
export function useConversationRun(id: string | undefined) {
  const snapshot = useStoreSelector(conversationRuns, (all) => (id ? all[id] : undefined));
  const locallyOwned = useStoreSelector(
    localRunIds,
    (ids) => !!snapshot && ids.has(snapshot.runId),
  );
  useEffect(() => {
    if (id && hasNativeBackend()) return retainConversationObservation(id);
  }, [id]);
  const isBusy = !!snapshot && snapshot.terminal === null;
  const isRemoteOwner =
    !!snapshot && (snapshot.ownerWindow !== windowRole() || (isBusy && !locallyOwned));
  return {
    snapshot,
    isBusy,
    isRemoteOwner,
    stop: () => (snapshot ? api.cancelRun(snapshot.runId) : Promise.resolve()),
  };
}
