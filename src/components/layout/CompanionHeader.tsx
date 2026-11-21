import { useState } from "react";
import { ArrowUpRightIcon as ArrowUpRight } from "@phosphor-icons/react/dist/csr/ArrowUpRight";
import { ClockCounterClockwiseIcon as History } from "@phosphor-icons/react/dist/csr/ClockCounterClockwise";
import { PushPinIcon as Pin } from "@phosphor-icons/react/dist/csr/PushPin";
import { PushPinSlashIcon as PinOff } from "@phosphor-icons/react/dist/csr/PushPinSlash";
import { GearSixIcon as Settings } from "@phosphor-icons/react/dist/csr/GearSix";
import { NotePencilIcon as SquarePen } from "@phosphor-icons/react/dist/csr/NotePencil";
import { LogoTile } from "@/components/brand/Logo";
import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { notify } from "@/features/notices/notice-store";
import { useSettings } from "@/features/settings/settings-store";
import { windowRole } from "@/features/window-controls/window-role";
import {
  hideCurrentWindow,
  maximizeMain,
  minimizeMain,
  openSettings,
  restoreMain,
  toggleAlwaysOnTop,
} from "@/features/window-controls/window-state";
import { useAgentActivity, useAgentVisual } from "@/graphics/agent-state";
import type { AgentVisualState, VisualActivity } from "@/graphics/protocol";
import { api, errorMessage } from "@/lib/tauri";
import { cn } from "@/lib/utils";

export type CompanionPresenceState =
  "idle" | "listening" | "thinking" | "memory-sync" | "responding" | "awaiting-approval" | "error";

interface ResolvePresenceInput {
  visual?: AgentVisualState | undefined;
  presence?: CompanionPresenceState | undefined;
  listening?: boolean | undefined;
  memorySync?: boolean | undefined;
}

/**
 * Maps real-time agent visual state, tool/memory activity, and voice/listening signals
 * into a unified companion presence state for the header orb and status pill.
 */
function resolvePresenceState({
  visual = "idle",
  presence,
  listening,
  memorySync,
}: ResolvePresenceInput): CompanionPresenceState {
  if (presence) return presence;
  if (listening) return "listening";
  if (memorySync) return "memory-sync";
  switch (visual) {
    case "thinking":
      return "thinking";
    case "streaming":
      return "responding";
    case "tool":
      return "memory-sync";
    case "awaiting-approval":
      return "awaiting-approval";
    case "error":
      return "error";
    case "completed":
    case "idle":
    default:
      return "idle";
  }
}

interface PresenceDescriptor {
  state: CompanionPresenceState;
  label: string;
  detail: string;
  tone: "calm" | "listening" | "thinking" | "sync" | "active" | "warning" | "danger";
  dotClass: string;
  haloClass: string;
  pillClass: string;
}

const prefersReducedMotion = () =>
  typeof window !== "undefined" &&
  typeof window.matchMedia === "function" &&
  window.matchMedia("(prefers-reduced-motion: reduce)")?.matches === true;

function getPresenceDescriptor(
  state: CompanionPresenceState,
  activity: VisualActivity = "none",
  reducedMotion = false,
): PresenceDescriptor {
  switch (state) {
    case "listening":
      return {
        state,
        label: "Listening",
        detail: "Capturing voice input",
        tone: "listening",
        dotClass: "bg-sky-400 shadow-[0_0_8px_rgba(56,189,248,0.85)]",
        haloClass: reducedMotion ? "opacity-0" : "bg-sky-400/50 animate-ping",
        pillClass: "border-sky-400/30 bg-[#0F1623]/90 text-sky-100",
      };
    case "thinking":
      return {
        state,
        label: "Thinking",
        detail: "Reasoning through context",
        tone: "thinking",
        dotClass: "bg-blue-400 shadow-[0_0_8px_rgba(96,165,250,0.85)]",
        haloClass: reducedMotion ? "opacity-0" : "bg-blue-400/45 animate-pulse",
        pillClass: "border-blue-400/30 bg-[#0F1623]/90 text-blue-100",
      };
    case "memory-sync": {
      const detail =
        activity === "web"
          ? "Searching web context"
          : activity === "scan"
            ? "Scanning memory & files"
            : activity === "compute"
              ? "Running analysis tool"
              : activity === "image"
                ? "Synthesizing visual"
                : "Syncing memory & tools";
      return {
        state,
        label: "Memory Sync",
        detail,
        tone: "sync",
        dotClass: "bg-indigo-400 shadow-[0_0_8px_rgba(129,140,248,0.85)]",
        haloClass: reducedMotion ? "opacity-0" : "bg-indigo-400/45 animate-ping",
        pillClass: "border-indigo-400/30 bg-[#0F1623]/90 text-indigo-100",
      };
    }
    case "responding":
      return {
        state,
        label: "Responding",
        detail: "Streaming response",
        tone: "active",
        dotClass: "bg-cyan-300 shadow-[0_0_10px_rgba(103,232,249,0.9)]",
        haloClass: reducedMotion ? "opacity-0" : "bg-cyan-300/55 animate-ping",
        pillClass: "border-cyan-400/35 bg-[#0F1623]/90 text-cyan-100",
      };
    case "awaiting-approval":
      return {
        state,
        label: "Awaiting Approval",
        detail: "Waiting for your confirmation",
        tone: "warning",
        dotClass: "bg-amber-400 shadow-[0_0_8px_rgba(251,191,36,0.85)]",
        haloClass: reducedMotion ? "opacity-0" : "bg-amber-400/45 animate-pulse",
        pillClass: "border-amber-400/35 bg-[#0F1623]/90 text-amber-100",
      };
    case "error":
      return {
        state,
        label: "Error",
        detail: "Run encountered an issue",
        tone: "danger",
        dotClass: "bg-rose-400 shadow-[0_0_8px_rgba(251,113,133,0.85)]",
        haloClass: "opacity-0",
        pillClass: "border-rose-400/35 bg-[#0F1623]/90 text-rose-100",
      };
    case "idle":
    default:
      return {
        state: "idle",
        label: "Idle",
        detail: "Companion ready",
        tone: "calm",
        dotClass: "bg-cyan-400/75 shadow-[0_0_6px_rgba(34,211,238,0.45)]",
        haloClass: "opacity-0",
        pillClass: "border-white/[0.08] bg-[#0F1623]/75 text-muted-foreground",
      };
  }
}

export interface PresenceCoreProps {
  presence?: CompanionPresenceState | undefined;
  listening?: boolean | undefined;
  memorySync?: boolean | undefined;
  compact?: boolean | undefined;
  className?: string | undefined;
}

/**
 * Ambient Presence Core pill: displays the companion's real-time cognitive state
 * with a luminous state orb, smooth transitions, and reduced-motion support.
 */
export function PresenceCore({
  presence,
  listening,
  memorySync,
  compact = false,
  className,
}: PresenceCoreProps) {
  const visual = useAgentVisual();
  const activity = useAgentActivity();
  const [reducedMotion] = useState(prefersReducedMotion);

  const resolvedState = resolvePresenceState({
    visual,
    presence,
    listening,
    memorySync,
  });
  const descriptor = getPresenceDescriptor(resolvedState, activity, reducedMotion);

  return (
    <div
      data-slot="companion-presence"
      data-presence-state={descriptor.state}
      data-presence-tone={descriptor.tone}
      data-presence-detail={descriptor.detail}
      data-reduced-motion={reducedMotion ? "true" : "false"}
      aria-label={`Companion status: ${descriptor.label}`}
      aria-live="polite"
      className={cn(
        "no-drag inline-flex shrink-0 items-center gap-1.5 rounded-full border px-2 py-0.5 text-[11px] leading-4 font-medium tracking-tight backdrop-blur-md transition-colors duration-200 ease-out select-none motion-reduce:transition-none",
        compact && "px-1.5 py-0.5 text-[10px]",
        descriptor.pillClass,
        className,
      )}
    >
      <span
        aria-hidden="true"
        data-slot="presence-orb"
        className="relative inline-flex size-1.5 shrink-0 items-center justify-center"
      >
        <span
          data-slot="presence-halo"
          className={cn(
            "absolute inline-flex size-full rounded-full motion-reduce:animate-none",
            descriptor.haloClass,
          )}
        />
        <span
          className={cn(
            "relative inline-flex size-1.5 rounded-full transition-colors duration-200 motion-reduce:transition-none",
            descriptor.dotClass,
          )}
        />
      </span>
      <span data-slot="presence-label" className="truncate">
        {descriptor.label}
      </span>
    </div>
  );
}

export interface CompanionHeaderProps {
  title: string;
  conversationId?: string | undefined;
  onToggleHistory: () => void;
  onNewConversation: () => void;
  navigationOpen?: boolean | undefined;
  maximized?: boolean | undefined;
  presence?: CompanionPresenceState | undefined;
  listening?: boolean | undefined;
  memorySync?: boolean | undefined;
}

const iconButton = "no-drag chrome-button";
const safe = (action: Promise<unknown>) =>
  void action.catch((e: unknown) => notify("error", errorMessage(e)));

function CaptionGlyph({ kind }: { kind: "minimize" | "maximize" | "restore" | "close" }) {
  return (
    <svg
      aria-hidden="true"
      width="12"
      height="12"
      viewBox="0 0 12 12"
      fill="none"
      stroke="currentColor"
      strokeWidth="1"
      className="size-3"
    >
      {kind === "minimize" && <path d="M1 6.5h10" />}
      {kind === "maximize" && <rect x="1.5" y="1.5" width="9" height="9" />}
      {kind === "restore" && (
        <>
          <path d="M3.5 3.5v-2h7v7h-2" />
          <rect x="1.5" y="3.5" width="7" height="7" />
        </>
      )}
      {kind === "close" && <path d="m1.5 1.5 9 9m0-9-9 9" />}
    </svg>
  );
}

export function CompanionHeader({
  title,
  conversationId,
  onToggleHistory,
  onNewConversation,
  navigationOpen,
  maximized = false,
  presence,
  listening,
  memorySync,
}: CompanionHeaderProps) {
  const companion = windowRole() === "companion";
  const { alwaysOnTop } = useSettings();
  const visual = useAgentVisual();
  const activity = useAgentActivity();
  const [reducedMotion] = useState(prefersReducedMotion);

  const resolvedState = resolvePresenceState({
    visual,
    presence,
    listening,
    memorySync,
  });
  const descriptor = getPresenceDescriptor(resolvedState, activity, reducedMotion);

  return (
    <header
      data-tauri-drag-region
      data-companion-presence={descriptor.state}
      className={cn("drag-region app-titlebar select-none", companion && "app-titlebar--companion")}
    >
      {companion ? (
        <div className="no-drag titlebar-navigation">
          <span
            data-slot="companion-avatar"
            data-presence-state={descriptor.state}
            className="relative inline-flex shrink-0 items-center justify-center"
          >
            <LogoTile className="size-5 rounded-md" interactive />
            <span
              aria-hidden="true"
              className={cn(
                "pointer-events-none absolute -right-0.5 -bottom-0.5 size-1.5 rounded-full ring-1 ring-[#080C14] transition-colors duration-200",
                descriptor.dotClass,
              )}
            />
          </span>
          <PresenceCore presence={presence} listening={listening} memorySync={memorySync} compact />
          <TooltipIconButton
            tooltip="Conversations"
            aria-expanded={navigationOpen}
            className={iconButton}
            onClick={onToggleHistory}
          >
            <History />
          </TooltipIconButton>
          <TooltipIconButton
            tooltip="New conversation"
            className={iconButton}
            onClick={onNewConversation}
          >
            <SquarePen />
          </TooltipIconButton>
        </div>
      ) : (
        <div data-tauri-drag-region className="titlebar-identity">
          <span
            data-slot="companion-avatar"
            data-presence-state={descriptor.state}
            className="no-drag relative inline-flex shrink-0 items-center justify-center"
          >
            <LogoTile className="no-drag size-5 rounded-md" interactive />
            <span
              aria-hidden="true"
              className={cn(
                "pointer-events-none absolute -right-0.5 -bottom-0.5 size-1.5 rounded-full ring-1 ring-[#080C14] transition-colors duration-200",
                descriptor.dotClass,
              )}
            />
          </span>
          <span data-tauri-drag-region className="titlebar-wordmark">
            Helios AI
          </span>
          <PresenceCore presence={presence} listening={listening} memorySync={memorySync} />
          <TooltipIconButton
            tooltip="Conversations"
            aria-expanded={navigationOpen}
            className={cn(iconButton, "titlebar-history min-[960px]:hidden")}
            onClick={onToggleHistory}
          >
            <History />
          </TooltipIconButton>
        </div>
      )}
      <div data-tauri-drag-region className="titlebar-title" title={title}>
        {title}
      </div>
      <div className="no-drag titlebar-controls">
        <div className="titlebar-actions">
          {companion ? (
            <>
              <TooltipIconButton
                tooltip="Open in app"
                className={iconButton}
                onClick={() =>
                  safe(
                    api.showMain(
                      conversationId ? { target: "conversation", id: conversationId } : null,
                    ),
                  )
                }
              >
                <ArrowUpRight />
              </TooltipIconButton>
              <TooltipIconButton
                tooltip={alwaysOnTop ? "Unpin from top" : "Keep on top"}
                className={iconButton}
                aria-pressed={alwaysOnTop}
                onClick={() => safe(toggleAlwaysOnTop())}
              >
                {alwaysOnTop ? <PinOff /> : <Pin />}
              </TooltipIconButton>
              <TooltipIconButton
                tooltip="Settings"
                className={iconButton}
                onClick={() => openSettings()}
              >
                <Settings />
              </TooltipIconButton>
            </>
          ) : (
            <>
              <TooltipIconButton
                tooltip="Settings"
                side="bottom"
                className={cn(iconButton, "min-[960px]:hidden")}
                onClick={() => openSettings()}
              >
                <Settings />
              </TooltipIconButton>
            </>
          )}
        </div>
        <div className="titlebar-captions">
          {companion ? (
            <TooltipIconButton
              tooltip="Hide (keeps running in the tray)"
              className="no-drag window-caption window-caption--close"
              onClick={() => safe(hideCurrentWindow())}
            >
              <CaptionGlyph kind="close" />
            </TooltipIconButton>
          ) : (
            <>
              <TooltipIconButton
                tooltip="Minimize"
                className="no-drag window-caption"
                onClick={() => safe(minimizeMain())}
              >
                <CaptionGlyph kind="minimize" />
              </TooltipIconButton>
              <TooltipIconButton
                tooltip={maximized ? "Restore" : "Maximize"}
                className="no-drag window-caption"
                onClick={() => safe(maximized ? restoreMain() : maximizeMain())}
              >
                <CaptionGlyph kind={maximized ? "restore" : "maximize"} />
              </TooltipIconButton>
              <TooltipIconButton
                tooltip="Close window"
                className="no-drag window-caption window-caption--close"
                onClick={() => safe(hideCurrentWindow())}
              >
                <CaptionGlyph kind="close" />
              </TooltipIconButton>
            </>
          )}
        </div>
      </div>
    </header>
  );
}
