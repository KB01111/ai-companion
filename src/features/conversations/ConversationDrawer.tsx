import { X } from "lucide-react";
import type { MouseEvent } from "react";

import { ThreadList } from "@/components/assistant-ui/elements/thread-list.aui";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

interface ConversationDrawerProps {
  open: boolean;
  onClose: () => void;
}

/** Conversation history as a slide-over, so the thread keeps the full width of a 620px window. */
export function ConversationDrawer({ open, onClose }: ConversationDrawerProps) {
  // Picking (or creating) a conversation is the end of the task: close the drawer.
  const closeOnPick = (event: MouseEvent<HTMLElement>) => {
    const target = event.target as HTMLElement;
    if (
      target.closest(
        '[data-slot="aui_thread-list-item-trigger"], [data-slot="aui_thread-list-new"]',
      )
    )
      onClose();
  };

  return (
    <>
      {open && (
        <div
          className="animate-fade absolute inset-0 z-10 bg-black/30"
          onClick={onClose}
          aria-hidden
        />
      )}
      <aside
        aria-label="Conversations"
        aria-hidden={!open}
        inert={!open}
        className={cn(
          "absolute inset-y-0 left-0 z-20 flex w-72 max-w-[85%] flex-col border-r bg-popover/95 shadow-pop backdrop-blur-xl",
          "transition-transform duration-(--duration-base) ease-(--ease-out)",
          open ? "translate-x-0" : "-translate-x-full",
        )}
      >
        <div className="flex h-9 shrink-0 items-center justify-between pr-1.5 pl-3 text-xs font-medium text-muted-foreground">
          Conversations
          <Button
            variant="ghost"
            size="icon"
            className="size-7"
            aria-label="Close conversations"
            onClick={onClose}
          >
            <X />
          </Button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-3" onClick={closeOnPick}>
          <ThreadList />
        </div>
      </aside>
    </>
  );
}
