"use client";

import { ThreadFollowupSuggestions } from "@/components/assistant-ui/elements/follow-up-suggestions.aui";
import { ThreadComponentsContext } from "@/components/assistant-ui/elements/thread.aui";
import { ComposerDock } from "@/components/chat/ComposerDock";
import { MessageBubble } from "@/components/chat/MessageBubble";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { BranchNavigation } from "@/features/conversations/BranchNavigation";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { cn } from "@/lib/utils";
import { ContextNotice } from "@/runtime/ContextNotice";
import { PassiveMessages } from "@/runtime/PassiveMessages";
import { RuntimeStatus } from "@/runtime/RuntimeStatus";
import {
  AuiIf,
  type AssistantState,
  SuggestionPrimitive,
  ThreadPrimitive,
  useAuiState,
} from "@assistant-ui/react";
import { ArrowDownIcon } from "@phosphor-icons/react/dist/csr/ArrowDown";
import {
  useCallback,
  useContext,
  useRef,
  useState,
  type FC,
  type UIEvent,
  type WheelEvent,
} from "react";

// Startup exposes a loading placeholder thread; treat it as a new chat so
// the composer mounts centered. Loads after startup keep the docked layout.
const isNewChatView = (s: AssistantState) =>
  s.thread.messages.length === 0 && (!s.thread.isLoading || s.threads.isLoading);

// A switched thread that is still fetching its history: skeleton, not welcome.
const isHistoryLoadingView = (s: AssistantState) =>
  s.thread.messages.length === 0 &&
  s.thread.isLoading &&
  !s.thread.isDisabled &&
  !s.threads.isLoading;

const ThreadHistorySkeleton: FC = () => (
  <div
    data-slot="aui_thread-history-skeleton"
    role="status"
    className="animate-in fade-in fill-mode-both flex flex-col gap-y-6 [animation-delay:150ms] [animation-duration:200ms]"
  >
    <span className="sr-only">Loading conversation</span>
    <Skeleton className="ml-auto h-9 w-2/5 rounded-xl motion-reduce:animate-none" />
    <div className="flex flex-col gap-y-2">
      <Skeleton className="h-4 w-11/12 motion-reduce:animate-none" />
      <Skeleton className="h-4 w-4/5 motion-reduce:animate-none" />
      <Skeleton className="h-4 w-3/5 motion-reduce:animate-none" />
    </div>
    <Skeleton className="ml-auto h-9 w-1/3 rounded-xl motion-reduce:animate-none" />
    <div className="flex flex-col gap-y-2">
      <Skeleton className="h-4 w-10/12 motion-reduce:animate-none" />
      <Skeleton className="h-4 w-2/3 motion-reduce:animate-none" />
    </div>
  </div>
);

/**
 * Centered, distraction-free message stream (`max-w-3xl` / `--thread-max-width`,
 * relaxed `1.6` line-height) with smart auto-scroll that sticks to the bottom
 * while streaming and pauses immediately when the user scrolls up.
 */
export const MessageStream: FC<{ autoFocus: boolean }> = ({ autoFocus }) => {
  const isEmpty = useAuiState(isNewChatView);
  const { Welcome = ThreadWelcome } = useContext(ThreadComponentsContext);
  const visible = useWindowVisible();
  const [userScrolledUp, setUserScrolledUp] = useState(false);
  const lastScrollTopRef = useRef(0);
  const lastScrollHeightRef = useRef(0);

  const handleViewportScroll = useCallback((e: UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    const atBottom = distanceFromBottom <= 24 || el.scrollHeight <= el.clientHeight;
    if (atBottom) {
      setUserScrolledUp(false);
    } else if (
      el.scrollTop < lastScrollTopRef.current - 2 &&
      el.scrollHeight === lastScrollHeightRef.current
    ) {
      setUserScrolledUp(true);
    }
    lastScrollTopRef.current = el.scrollTop;
    lastScrollHeightRef.current = el.scrollHeight;
  }, []);

  const handleViewportWheel = useCallback((e: WheelEvent<HTMLDivElement>) => {
    if (e.deltaY < 0) {
      setUserScrolledUp(true);
    }
  }, []);

  return (
    <ThreadPrimitive.Root
      className="aui-root aui-thread-root @container flex h-full flex-col"
      style={{
        ["--thread-max-width" as string]: "var(--workspace-thread-width, 48rem)",
        ["--composer-bg" as string]: "color-mix(in oklab, var(--color-muted) 30%, transparent)",
        ["--composer-radius" as string]: "1rem",
        ["--composer-padding" as string]: "8px",
      }}
    >
      <ThreadPrimitive.Viewport
        turnAnchor="bottom"
        autoScroll={visible && !userScrolledUp}
        scrollToBottomOnRunStart={visible}
        scrollToBottomOnInitialize={visible}
        scrollToBottomOnThreadSwitch={visible}
        onScroll={handleViewportScroll}
        onWheel={handleViewportWheel}
        data-slot="aui_thread-viewport"
        className="relative flex flex-1 flex-col overflow-x-hidden overflow-y-auto"
      >
        {/* The rain calms behind the reading column once there is something to read; an empty
            chat keeps the full current around its welcome. */}
        <div
          data-rain-calm={isEmpty ? undefined : ""}
          className={cn(
            "mx-auto flex w-full max-w-3xl max-w-(--thread-max-width) flex-1 flex-col px-4 pt-4 leading-[1.6]",
            isEmpty && "justify-center",
          )}
        >
          <AuiIf condition={isNewChatView}>
            <Welcome />
          </AuiIf>
          <AuiIf condition={isHistoryLoadingView}>
            <ThreadHistorySkeleton />
          </AuiIf>

          <ContextNotice />
          <RuntimeStatus />
          <BranchNavigation />

          <div
            data-slot="aui_message-group"
            className="mb-14 flex flex-col gap-y-6 leading-[1.6] empty:hidden"
          >
            <PassiveMessages>
              <ThreadPrimitive.Messages>{() => <MessageBubble />}</ThreadPrimitive.Messages>
            </PassiveMessages>
          </div>
        </div>

        {/* Keep the sticky footer directly under the viewport so it follows the scrollport.
            The footer itself stays transparent: only the composer box is opaque, so no outer
            block shows against the aurora. Messages scroll underneath the padding gap. */}
        <ThreadPrimitive.ViewportFooter
          className={cn(
            "aui-thread-viewport-footer relative mx-auto flex w-full max-w-3xl max-w-(--thread-max-width) flex-col gap-3 overflow-visible bg-transparent px-4 pt-4 pb-4 md:pb-6",
            !isEmpty && "sticky bottom-0 mt-auto",
          )}
        >
          <ThreadScrollToBottom onJump={() => setUserScrolledUp(false)} />
          <ThreadFollowupSuggestions />
          <ComposerDock autoFocus={autoFocus} />
          <AuiIf condition={(s) => isNewChatView(s) && s.composer.isEmpty}>
            <ThreadSuggestions />
          </AuiIf>
        </ThreadPrimitive.ViewportFooter>
      </ThreadPrimitive.Viewport>
    </ThreadPrimitive.Root>
  );
};

const ThreadScrollToBottom: FC<{ onJump?: () => void }> = ({ onJump }) => {
  return (
    <ThreadPrimitive.ScrollToBottom asChild>
      <Button
        type="button"
        variant="outline"
        size="sm"
        aria-label="Jump to latest"
        onClick={onJump}
        className="aui-thread-scroll-to-bottom group/scroll border-border/80 bg-card/85 text-foreground hover:bg-accent/90 dark:border-white/[0.08] dark:bg-[#0F1623]/90 dark:hover:bg-[#162033] absolute -top-12 z-10 flex h-8 items-center gap-1.5 self-center rounded-full px-3.5 text-xs font-medium shadow-lg backdrop-blur-md transition-[opacity,scale,background-color,border-color] duration-200 ease-(--ease-out) active:scale-[0.98] disabled:pointer-events-none disabled:scale-90 disabled:opacity-0 motion-reduce:transition-none"
      >
        <ArrowDownIcon className="text-primary size-3.5 transition-transform duration-200 ease-(--ease-spring) group-hover/scroll:translate-y-0.5 motion-reduce:transition-none" />
        <span>Jump to latest</span>
      </Button>
    </ThreadPrimitive.ScrollToBottom>
  );
};

const ThreadWelcome: FC = () => {
  return (
    <div className="aui-thread-welcome-root mb-6 flex flex-col px-2">
      <p className="aui-thread-welcome-message-inner fade-in slide-in-from-bottom-1 animate-in fill-mode-both text-2xl font-medium tracking-tight duration-200">
        How can I help you today?
      </p>
    </div>
  );
};

const ThreadSuggestions: FC = () => {
  return (
    <div className="aui-thread-welcome-suggestions flex w-full flex-col">
      <ThreadPrimitive.Suggestions>{() => <ThreadSuggestionItem />}</ThreadPrimitive.Suggestions>
    </div>
  );
};

const ThreadSuggestionItem: FC = () => {
  return (
    <div className="aui-thread-welcome-suggestion-display fade-in slide-in-from-bottom-2 animate-in fill-mode-both duration-200">
      <SuggestionPrimitive.Trigger send asChild>
        <button
          type="button"
          className="aui-thread-welcome-suggestion group hover:bg-foreground/[0.03] focus-visible:ring-ring flex w-full items-baseline gap-2.5 rounded-md px-2 py-2 text-start text-sm transition-colors outline-none focus-visible:ring-1 active:scale-[0.98] motion-reduce:transition-none"
        >
          <span
            aria-hidden
            className="text-muted-foreground/60 group-hover:text-link font-mono text-xs transition-[color,translate] duration-200 ease-(--ease-spring) group-hover:translate-x-0.5 motion-reduce:transition-none"
          >
            {">"}
          </span>
          <span className="min-w-0 flex-1 truncate">
            <SuggestionPrimitive.Title className="aui-thread-welcome-suggestion-text-1 text-foreground" />{" "}
            <SuggestionPrimitive.Description className="aui-thread-welcome-suggestion-text-2 text-muted-foreground empty:hidden" />
          </span>
        </button>
      </SuggestionPrimitive.Trigger>
    </div>
  );
};
