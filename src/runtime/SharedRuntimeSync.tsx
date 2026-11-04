import { useEffect } from "react";
import { useAui, useAuiState, type AssistantRuntime } from "@assistant-ui/react";
import { events } from "@/bindings";
import { hasNativeBackend } from "@/lib/tauri";
import { nativeEventWindow } from "@/features/window-controls/window-role";
import { putConversation } from "@/features/conversations/conversation-store";
import { loadSettings } from "@/features/settings/settings-store";
import { refreshProviders } from "@/features/settings/providers-store";
import { visibilityStore } from "@/features/window-controls/window-state";
import { acceptSharedState, historyChanges } from "./shared-state";
import { toRepository } from "./thread-adapters";
import { loadPagedHistory } from "./paged-history";
import { conversationRuns, releaseReconciledRun } from "./conversation-run";

/** Refreshes caches in place; never remounts/replaces a runtime or imports into a live owner. */
export function SharedRuntimeSync({ runtime }: { runtime: AssistantRuntime }) {
  const aui = useAui();
  const selectedId = useAuiState((s) => s.threadListItem.remoteId);
  useEffect(() => {
    if (!hasNativeBackend()) return;
    let disposed = false;
    let generation = 0;
    let unlisten: (() => void) | undefined;
    let reloading: Promise<void> | undefined;
    let reloadAgain = false;
    const reloadList = () => {
      if (reloading) {
        reloadAgain = true;
        return;
      }
      reloading = runtime.threads
        .reload()
        .catch(() => undefined)
        .finally(() => {
          reloading = undefined;
          if (reloadAgain && !disposed) {
            reloadAgain = false;
            reloadList();
          }
        });
    };
    const refreshSelected = async (id: string, deleted: boolean) => {
      const selected = aui.threadListItem().getState().remoteId;
      if (selected !== id) return;
      const token = ++generation;
      if (deleted) {
        if (id.startsWith("temporary-")) runtime.thread.import({ messages: [] });
        aui.threads().switchToNewThread();
        return;
      }
      const completed = conversationRuns.get()[id];
      const snapshot = await loadPagedHistory(id);
      if (disposed || token !== generation || aui.threadListItem().getState().remoteId !== id)
        return;
      putConversation(snapshot.conversation);
      if (!runtime.thread.getState().isRunning) {
        runtime.thread.import(toRepository(snapshot));
        if (completed?.terminal) releaseReconciledRun(id, completed.runId);
      }
    };
    const unsubscribe = historyChanges.subscribe(() => {
      const change = historyChanges.get();
      if (!change) return;
      if (change.deleted && change.id.startsWith("temporary-")) {
        const list = runtime.threads.getState();
        const ids = new Set([
          ...Object.keys(list.threadItems ?? {}),
          ...list.threadIds,
          ...list.archivedThreadIds,
          list.mainThreadId,
        ]);
        for (const local of ids) {
          const item = runtime.threads.getItemById(local);
          if (item.getState().remoteId !== change.id) continue;
          const thread = runtime.threads.getById(local);
          thread.import({ messages: [] });
          void thread.composer.reset().finally(() => item.detach());
        }
      }
      void refreshSelected(change.id, change.deleted).catch(() => undefined);
      reloadList();
    });
    const refresh = () => {
      void loadSettings().catch(() => undefined);
      void refreshProviders().catch(() => undefined);
      const id = aui.threadListItem().getState().remoteId;
      if (id) void refreshSelected(id, false).catch(() => undefined);
      reloadList();
    };
    const unsubscribeVisibility = visibilityStore.subscribe(() => {
      if (visibilityStore.get()) refresh();
    });
    window.addEventListener("online", refresh);
    void events
      .sharedStateChanged(nativeEventWindow())
      .listen(({ payload }) => acceptSharedState(payload))
      .then((off) => {
        if (disposed) off();
        else {
          unlisten = off;
          refresh();
        }
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      generation++;
      unlisten?.();
      unsubscribe();
      unsubscribeVisibility();
      window.removeEventListener("online", refresh);
    };
  }, [aui, runtime, selectedId]);
  return null;
}
