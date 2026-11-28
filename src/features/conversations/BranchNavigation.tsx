import { useRef, useState } from "react";
import { useAui, useAuiState } from "@assistant-ui/react";
import { GitForkIcon } from "@phosphor-icons/react/dist/csr/GitFork";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import { useStore } from "@/lib/store";
import { conversationRuns } from "@/runtime/conversation-run";
import { useDisplayedConversationRun } from "@/runtime/conversation-run-context";
import { earlierHistory, historyPages, loadPagedHistory } from "@/runtime/paged-history";
import { toRepository } from "@/runtime/thread-adapters";
import { putConversation } from "./conversation-store";

/** An app-owned picker uses lightweight leaf metadata instead of loading alternate bodies. */
export function BranchNavigation() {
  const aui = useAui();
  const id = useAuiState((s) => s.threadListItem.remoteId);
  const running = useAuiState((s) => s.thread.isRunning);
  const observed = useDisplayedConversationRun();
  const pages = useStore(historyPages);
  const page = id ? pages[id] : undefined;
  const [busy, setBusy] = useState(false);
  const [errorState, setErrorState] = useState<{ convId: string | undefined; message: string }>({
    convId: undefined,
    message: "",
  });
  const controls = useRef<HTMLDivElement>(null);
  const error = errorState.convId === id ? errorState.message : "";
  const disabled = busy || running || !!observed?.isBusy;
  const current = () => aui.threadListItem().getState().remoteId === id;
  const isThreadBusy = (convId: string) => {
    const snap = conversationRuns.get()[convId];
    return aui.thread().getState().isRunning || Boolean(snap && !snap.terminal);
  };
  async function act(action: () => Promise<void>) {
    setBusy(true);
    setErrorState({ convId: id, message: "" });
    try {
      await action();
    } catch (e) {
      if (current()) setErrorState({ convId: id, message: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  }
  if (!id || !page?.headId) return null;
  return (
    <div
      ref={controls}
      className="mb-3 flex flex-wrap items-center justify-end gap-2 text-xs"
      aria-label="Conversation branches"
    >
      {page.nextCursor && (
        <Button
          variant="outline"
          size="sm"
          disabled={disabled}
          onClick={() =>
            void act(async () => {
              const viewport = controls.current?.closest<HTMLElement>(
                '[data-slot="aui_thread-viewport"]',
              );
              const top = viewport?.scrollTop ?? 0;
              const height = viewport?.scrollHeight ?? 0;
              const older = await earlierHistory(id);
              if (current() && !isThreadBusy(id)) {
                aui.thread().import(toRepository(older));
                requestAnimationFrame(() => {
                  if (!current()) return;
                  if (viewport) viewport.scrollTop = top + viewport.scrollHeight - height;
                  if (!older.nextCursor)
                    controls.current
                      ?.querySelector<HTMLElement>("select:not(:disabled),button:not(:disabled)")
                      ?.focus();
                });
              }
            })
          }
        >
          Load earlier messages
        </Button>
      )}
      {page.branches.length > 1 && (
        <label className="flex items-center gap-2 text-muted-foreground">
          Branch
          <select
            aria-label="Selected branch"
            className="max-w-52 rounded-md border bg-background p-1.5 text-foreground"
            value={page.headId}
            disabled={disabled}
            onChange={(e) => {
              const head = e.target.value;
              void act(async () => {
                await api.selectBranch(id, head);
                const selected = await loadPagedHistory(id, true);
                if (current() && !isThreadBusy(id)) aui.thread().import(toRepository(selected));
              });
            }}
          >
            {page.branches.map((branch, index) => (
              <option key={branch.id} value={branch.id}>
                {index + 1} · {new Date(branch.createdAt).toLocaleString()}
              </option>
            ))}
          </select>
        </label>
      )}
      <Button
        variant="ghost"
        size="sm"
        className="h-7 gap-1.5 rounded-full px-2.5 text-xs font-normal text-muted-foreground hover:text-foreground"
        disabled={disabled}
        onClick={() =>
          void act(async () => {
            const fork = await api.forkConversation(id, page.headId!);
            putConversation(fork);
            await aui.threads().reload();
            if (current()) aui.threads().switchToThread(fork.id);
          })
        }
      >
        <GitForkIcon className="size-3.5" />
        New chat from branch
      </Button>
      {error && (
        <p role="alert" className="w-full text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
