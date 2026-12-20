import { useRef, type MouseEvent } from "react";

import { ThreadList } from "@/components/assistant-ui/elements/thread-list.aui";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { closeSettings } from "@/features/window-controls/window-state";
import { workspacePageStore } from "@/features/workspace/workspace-page";

interface ConversationDrawerProps {
  open: boolean;
  onClose: () => void;
  focusSearch?: boolean;
  returnToComposer?: boolean;
}

/** Conversation history as a slide-over, so the thread keeps the full width of a 620px window. */
export function ConversationDrawer({
  open,
  onClose,
  focusSearch = false,
  returnToComposer = false,
}: ConversationDrawerProps) {
  const content = useRef<HTMLDivElement>(null);
  // Picking (or creating) a conversation is the end of the task: close the drawer.
  const closeOnPick = (event: MouseEvent<HTMLElement>) => {
    const target = event.target as HTMLElement;
    if (
      target.closest(
        '[data-slot="aui_thread-list-item-trigger"], [data-slot="aui_thread-list-new"]',
      )
    ) {
      closeSettings();
      workspacePageStore.set("chat");
      onClose();
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
    >
      <DialogContent
        ref={content}
        aria-describedby={undefined}
        // A drawer pinned to the left edge slides in from it, rather than zooming from the centre
        // like a dialog.
        className="inset-y-0 left-0 flex h-full max-h-none w-72 max-w-[85%] translate-x-0 translate-y-0 flex-col gap-0 overflow-hidden rounded-none border-y-0 border-l-0 p-0 shadow-pop duration-300 ease-(--ease-out) data-[state=closed]:slide-out-to-left data-[state=closed]:zoom-out-100! data-[state=open]:slide-in-from-left data-[state=open]:zoom-in-100! sm:max-w-[85%]"
        onOpenAutoFocus={(event) => {
          if (!focusSearch) return;
          const search = content.current?.querySelector<HTMLInputElement>(
            '[data-slot="aui_thread-list-search"] input',
          );
          if (search) {
            event.preventDefault();
            search.focus();
          }
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          // The pill disappears when it opens history. Continue directly in the draft.
          if (returnToComposer) {
            const input = document.querySelector<HTMLTextAreaElement>(".aui-composer-input");
            if (input) {
              input.focus();
              return;
            }
          }
          document.querySelector<HTMLButtonElement>('button[aria-label="Conversations"]')?.focus();
        }}
      >
        <DialogTitle className="flex h-14 shrink-0 items-center border-b px-4 text-base font-semibold tracking-tight">
          Conversations
        </DialogTitle>
        <div
          className="conversation-drawer min-h-0 flex-1 overflow-y-auto px-3 py-3"
          onClick={closeOnPick}
        >
          <ThreadList />
        </div>
      </DialogContent>
    </Dialog>
  );
}
