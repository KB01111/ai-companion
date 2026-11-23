import { ArrowUpRightIcon as ArrowUpRight } from "@phosphor-icons/react/dist/csr/ArrowUpRight";
import { ClockCounterClockwiseIcon as History } from "@phosphor-icons/react/dist/csr/ClockCounterClockwise";
import { PushPinIcon as Pin } from "@phosphor-icons/react/dist/csr/PushPin";
import { PushPinSlashIcon as PinOff } from "@phosphor-icons/react/dist/csr/PushPinSlash";
import { GearSixIcon as Settings } from "@phosphor-icons/react/dist/csr/GearSix";
import { NotePencilIcon as SquarePen } from "@phosphor-icons/react/dist/csr/NotePencil";
import { LogoTile } from "@/components/brand/Logo";
import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { useSettings } from "@/features/settings/settings-store";
import {
  hideCurrentWindow,
  maximizeMain,
  minimizeMain,
  openSettings,
  restoreMain,
  toggleAlwaysOnTop,
} from "@/features/window-controls/window-state";
import { windowRole } from "@/features/window-controls/window-role";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";
import { cn } from "@/lib/utils";

interface TitlebarProps {
  title: string;
  conversationId?: string | undefined;
  onToggleHistory: () => void;
  onNewConversation: () => void;
  navigationOpen?: boolean;
  maximized?: boolean;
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

export function Titlebar({
  title,
  conversationId,
  onToggleHistory,
  onNewConversation,
  navigationOpen,
  maximized = false,
}: TitlebarProps) {
  const companion = windowRole() === "companion";
  const { alwaysOnTop } = useSettings();
  return (
    <header
      data-tauri-drag-region
      className={cn("drag-region app-titlebar select-none", companion && "app-titlebar--companion")}
    >
      {companion ? (
        <div className="no-drag titlebar-navigation">
          <LogoTile className="size-5 rounded-md" interactive />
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
          <LogoTile className="no-drag size-5 rounded-md" interactive />
          <span data-tauri-drag-region className="titlebar-wordmark">
            Helios AI
          </span>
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
