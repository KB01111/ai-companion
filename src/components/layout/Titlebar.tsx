import { History, Maximize2, Minimize2, Pin, PinOff, Settings, SquarePen, X } from "lucide-react";

import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { useSettings } from "@/features/settings/settings-store";
import {
  openSettings,
  togglePresentation,
  toggleAlwaysOnTop,
  hideCurrentWindow,
} from "@/features/window-controls/window-state";
import { windowRole } from "@/features/window-controls/window-role";
import { cn } from "@/lib/utils";

interface TitlebarProps {
  title: string;
  /** Show the conversation controls (only meaningful in the expanded view). */
  expanded: boolean;
  onToggleHistory: () => void;
  onNewConversation: () => void;
  className?: string;
}

const iconButton = "size-7 text-muted-foreground hover:text-foreground no-drag";

/**
 * Frameless window chrome: a drag region plus the controls Windows would normally draw.
 * Closing only hides the window; the app keeps running in the tray until "Quit".
 */
export function Titlebar({
  title,
  expanded,
  onToggleHistory,
  onNewConversation,
  className,
}: TitlebarProps) {
  const { alwaysOnTop } = useSettings();

  return (
    <header
      data-tauri-drag-region
      className={cn("drag-region flex h-9 shrink-0 items-center gap-1 px-2 select-none", className)}
    >
      <div className="no-drag flex items-center gap-0.5">
        <TooltipIconButton
          tooltip="Conversations"
          side="bottom"
          className={iconButton}
          onClick={onToggleHistory}
        >
          <History />
        </TooltipIconButton>
        <TooltipIconButton
          tooltip="New conversation"
          side="bottom"
          className={iconButton}
          onClick={onNewConversation}
        >
          <SquarePen />
        </TooltipIconButton>
      </div>

      <div
        data-tauri-drag-region
        className="min-w-0 flex-1 truncate text-center text-xs font-medium text-muted-foreground"
      >
        {title}
      </div>

      <div className="no-drag flex items-center gap-0.5">
        {windowRole() === "companion" && (
          <TooltipIconButton
            tooltip={alwaysOnTop ? "Unpin from top" : "Keep on top"}
            side="bottom"
            className={cn(iconButton, alwaysOnTop && "text-foreground")}
            aria-pressed={alwaysOnTop}
            onClick={() => void toggleAlwaysOnTop()}
          >
            {alwaysOnTop ? <PinOff /> : <Pin />}
          </TooltipIconButton>
        )}
        <TooltipIconButton
          tooltip="Settings"
          side="bottom"
          className={iconButton}
          onClick={() => openSettings()}
        >
          <Settings />
        </TooltipIconButton>
        <TooltipIconButton
          tooltip={expanded ? "Chat panel" : "Larger view"}
          side="bottom"
          className={iconButton}
          onClick={() => void togglePresentation()}
        >
          {expanded ? <Minimize2 /> : <Maximize2 />}
        </TooltipIconButton>
        <TooltipIconButton
          tooltip="Hide (keeps running in the tray)"
          side="bottom"
          className={cn(iconButton, "hover:bg-destructive/15 hover:text-destructive")}
          onClick={() => void hideCurrentWindow()}
        >
          <X />
        </TooltipIconButton>
      </div>
    </header>
  );
}
