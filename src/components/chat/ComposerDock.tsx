"use client";

import { ComposerAttachments } from "@/components/assistant-ui/elements/attachment.aui";
import { ThreadComponentsContext } from "@/components/assistant-ui/elements/thread.aui";
import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { Button } from "@/components/ui/button";
import { useAgentVisual } from "@/graphics/agent-state";
import type { AgentVisualState } from "@/graphics/protocol";
import { useFxRegion } from "@/graphics/useFxRegion";
import { useDisplayedConversationRun } from "@/runtime/conversation-run-context";
import { AuiIf, type AssistantState, ComposerPrimitive, useAuiState } from "@assistant-ui/react";
import { ArrowUpIcon } from "@phosphor-icons/react/dist/csr/ArrowUp";
import { MicrophoneIcon as MicIcon } from "@phosphor-icons/react/dist/csr/Microphone";
import { PlayIcon } from "@phosphor-icons/react/dist/csr/Play";
import { SquareIcon } from "@phosphor-icons/react/dist/csr/Square";
import { useContext, useState, type FC } from "react";

const shouldShowComposerResume = (s: AssistantState) =>
  !!s.thread.canResume && s.composer.type === "thread" && s.composer.isEmpty;

/** How strongly the composer's rim glows: calm at rest, brighter when focused, full while the agent works. */
function composerRimLevel(state: AgentVisualState, focused: boolean): number {
  if (state === "idle" || state === "completed") return focused ? 0.7 : 0.25;
  return 1;
}

/**
 * Floating glassmorphic bottom-anchored input dock with auto-expanding textarea,
 * attachment/voice triggers, model & profile pill selectors, and keyboard hint.
 */
export const ComposerDock: FC<{ autoFocus: boolean }> = ({ autoFocus }) => {
  const run = useDisplayedConversationRun();
  const blocked = run?.isBusy && run.isRemoteOwner;
  const visual = useAgentVisual();
  const [focused, setFocused] = useState(false);
  const rim = useFxRegion<HTMLDivElement>({
    kind: "rim",
    level: composerRimLevel(visual, focused),
  });

  return (
    <ComposerPrimitive.Root
      className="aui-composer-root relative flex w-full flex-col"
      onSubmitCapture={(e) => {
        if (blocked) {
          e.preventDefault();
          e.stopPropagation();
        }
      }}
    >
      <div
        {...rim}
        data-slot="aui_composer-shell"
        onFocus={() => setFocused(true)}
        onBlur={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget)) setFocused(false);
        }}
        className="border-border/80 bg-card/85 focus-within:border-primary/45 dark:border-white/[0.08] dark:bg-[#0F1623]/90 dark:focus-within:border-primary/50 data-[dragging=true]:border-ring relative flex w-full cursor-text flex-col gap-2 rounded-(--composer-radius) border p-(--composer-padding) shadow-lg backdrop-blur-md transition-[border-color,box-shadow,background-color] duration-200 focus-within:shadow-[0_0_0_1px_rgba(56,189,248,0.16),0_12px_32px_-8px_rgba(2,6,23,0.55)] data-[dragging=true]:border-dashed data-[dragging=true]:bg-[color-mix(in_oklab,var(--color-accent)_50%,var(--color-background))] motion-reduce:transition-none"
      >
        <ComposerAttachments />
        <ComposerPrimitive.Input
          onKeyDownCapture={(e) => {
            if (blocked && e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              e.stopPropagation();
            }
          }}
          placeholder="Message Helios…"
          className="aui-composer-input caret-primary placeholder:text-muted-foreground/60 max-h-48 min-h-10 w-full resize-none bg-transparent px-2.5 py-1 text-base leading-6 outline-none"
          rows={1}
          autoFocus={autoFocus}
          enterKeyHint="send"
          aria-label="Message input"
        />
        <ComposerAction />
      </div>
      <div
        data-slot="aui_composer-hint"
        aria-hidden
        className="text-muted-foreground/65 mt-1.5 hidden items-center justify-end gap-2 px-2 text-[11px] select-none sm:flex"
      >
        <span>
          <kbd className="border-border/70 bg-muted/40 dark:border-white/[0.08] dark:bg-[#0F1623]/80 rounded border px-1 py-0.5 font-mono text-[10px]">
            Enter
          </kbd>{" "}
          to send
        </span>
        <span className="opacity-40">·</span>
        <span>
          <kbd className="border-border/70 bg-muted/40 dark:border-white/[0.08] dark:bg-[#0F1623]/80 rounded border px-1 py-0.5 font-mono text-[10px]">
            Shift + Enter
          </kbd>{" "}
          for newline
        </span>
      </div>
    </ComposerPrimitive.Root>
  );
};

const ComposerAction: FC = () => {
  const run = useDisplayedConversationRun();
  const blocked = !!run?.isBusy && run.isRemoteOwner;
  const { ComposerExtra } = useContext(ThreadComponentsContext);
  // The stop control only cancels the send while no run it could stop is going.
  const isSending = useAuiState(
    (s) =>
      s.composer.submission !== undefined && !(s.thread.isRunning && s.thread.capabilities.cancel),
  );

  return (
    <div className="aui-composer-action-wrapper relative flex items-center justify-between gap-2">
      {ComposerExtra && (
        <div className="aui-composer-action-start flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
          <ComposerExtra />
        </div>
      )}
      <div className="flex items-center gap-1.5">
        <AuiIf condition={(s) => s.thread.capabilities.dictation}>
          <AuiIf condition={(s) => s.composer.dictation == null}>
            <ComposerPrimitive.Dictate asChild>
              <TooltipIconButton
                tooltip="Voice input"
                side="bottom"
                type="button"
                variant="ghost"
                size="icon"
                className="aui-composer-dictate text-muted-foreground hover:text-foreground size-7 rounded-full active:scale-[0.98]"
                aria-label="Start voice input"
              >
                <MicIcon className="aui-composer-dictate-icon size-4" />
              </TooltipIconButton>
            </ComposerPrimitive.Dictate>
          </AuiIf>
          <AuiIf condition={(s) => s.composer.dictation != null}>
            <ComposerPrimitive.StopDictation asChild>
              <TooltipIconButton
                tooltip="Stop dictation"
                side="bottom"
                type="button"
                variant="ghost"
                size="icon"
                className="aui-composer-stop-dictation text-destructive size-7 rounded-full active:scale-[0.98]"
                aria-label="Stop voice input"
              >
                <SquareIcon className="aui-composer-stop-dictation-icon size-3.5 animate-pulse fill-current" />
              </TooltipIconButton>
            </ComposerPrimitive.StopDictation>
          </AuiIf>
        </AuiIf>
        <AuiIf
          condition={(s) =>
            (!s.composer.canCancel ||
              (s.thread.voice !== undefined && s.composer.submission === undefined)) &&
            !shouldShowComposerResume(s)
          }
        >
          <ComposerPrimitive.Send asChild>
            <TooltipIconButton
              tooltip="Send message"
              side="bottom"
              type="button"
              variant="default"
              size="icon"
              className="aui-composer-send size-7 rounded-full active:scale-[0.98]"
              aria-label="Send message"
              disabled={blocked}
            >
              <ArrowUpIcon className="aui-composer-send-icon size-4" />
            </TooltipIconButton>
          </ComposerPrimitive.Send>
        </AuiIf>
        {blocked && (
          <Button
            type="button"
            size="icon"
            className="aui-composer-cancel size-7 rounded-full active:scale-[0.98]"
            aria-label="Stop responding"
            onClick={() => void run.stop()}
          >
            <SquareIcon className="size-3.5 fill-current" />
          </Button>
        )}
        <AuiIf condition={shouldShowComposerResume}>
          <ComposerPrimitive.Resume asChild>
            <TooltipIconButton
              tooltip="Resume generating"
              side="bottom"
              type="button"
              variant="default"
              size="icon"
              className="aui-composer-resume size-7 rounded-full active:scale-[0.98]"
              aria-label="Resume generating"
            >
              <PlayIcon className="aui-composer-resume-icon size-4" />
            </TooltipIconButton>
          </ComposerPrimitive.Resume>
        </AuiIf>
        <AuiIf
          condition={(s) =>
            s.composer.canCancel &&
            (s.thread.voice === undefined || s.composer.submission !== undefined)
          }
        >
          <ComposerPrimitive.Cancel asChild>
            <Button
              type="button"
              variant="default"
              size="icon"
              className="aui-composer-cancel size-7 rounded-full active:scale-[0.98]"
              aria-label={isSending ? "Cancel sending" : "Stop generating"}
            >
              <SquareIcon className="aui-composer-cancel-icon size-3.5 fill-current" />
            </Button>
          </ComposerPrimitive.Cancel>
        </AuiIf>
      </div>
    </div>
  );
};
