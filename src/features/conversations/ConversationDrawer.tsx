import { useRef, type MouseEvent } from "react";

import { ThreadList } from "@/components/assistant-ui/elements/thread-list.aui";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { closeSettings } from "@/features/window-controls/window-state";

interface ConversationDrawerProps {
  open: boolean;
  onClose: () => void;
  focusSearch?: boolean;
}

/** Conversation history as a slide-over, so the thread keeps the full width of a 620px window. */
export function ConversationDrawer({
  open,
  onClose,
  focusSearch = false,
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
        className="inset-y-0 left-0 flex h-full w-72 max-w-[85%] translate-x-0 translate-y-0 flex-col gap-0 rounded-none border-y-0 border-l-0 border-r border-white/[0.08] bg-[#0F1623]/95 p-0 backdrop-blur-xl shadow-pop duration-300 ease-(--ease-out) data-[state=closed]:slide-out-to-left data-[state=closed]:zoom-out-100! data-[state=open]:slide-in-from-left data-[state=open]:zoom-in-100! sm:max-w-[85%]"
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
          document.querySelector<HTMLButtonElement>('button[aria-label="Conversations"]')?.focus();
        }}
      >
        <DialogTitle className="flex h-12 shrink-0 items-center border-b border-white/[0.08] bg-[#080C14]/50 pl-3.5 text-xs font-medium tracking-wide text-muted-foreground">
          Conversations
        </DialogTitle>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pt-2 pb-3" onClick={closeOnPick}>
          <ThreadList />
        </div>
      </DialogContent>
    </Dialog>
  );
}
