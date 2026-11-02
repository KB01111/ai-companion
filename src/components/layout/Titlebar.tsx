import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ArrowUpRightIcon as ArrowUpRight } from "@phosphor-icons/react/dist/csr/ArrowUpRight";
import { ClockCounterClockwiseIcon as History } from "@phosphor-icons/react/dist/csr/ClockCounterClockwise";
import { CornersOutIcon as Maximize2 } from "@phosphor-icons/react/dist/csr/CornersOut";
import { CopySimpleIcon as Minimize } from "@phosphor-icons/react/dist/csr/CopySimple";
import { MinusIcon as Minus } from "@phosphor-icons/react/dist/csr/Minus";
import { PushPinIcon as Pin } from "@phosphor-icons/react/dist/csr/PushPin";
import { PushPinSlashIcon as PinOff } from "@phosphor-icons/react/dist/csr/PushPinSlash";
import { GearSixIcon as Settings } from "@phosphor-icons/react/dist/csr/GearSix";
import { NotePencilIcon as SquarePen } from "@phosphor-icons/react/dist/csr/NotePencil";
import { XIcon as X } from "@phosphor-icons/react/dist/csr/X";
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
import { api, errorMessage, hasNativeBackend } from "@/lib/tauri";
import { cn } from "@/lib/utils";
import appIcon from "../../../src-tauri/app-icon.png";

interface TitlebarProps {
  title: string;
  conversationId?: string | undefined;
  onToggleHistory: () => void;
  onNewConversation: () => void;
  navigationOpen?: boolean;
}
const iconButton = "no-drag size-8 rounded-lg text-muted-foreground hover:text-accent-foreground";
const safe = (action: Promise<unknown>) =>
  void action.catch((e: unknown) => notify("error", errorMessage(e)));

export function Titlebar({
  title,
  conversationId,
  onToggleHistory,
  onNewConversation,
  navigationOpen,
}: TitlebarProps) {
  const companion = windowRole() === "companion";
  const { alwaysOnTop } = useSettings();
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (companion || !hasNativeBackend()) return;
    let disposed = false;
    let off: (() => void) | undefined;
    const native = getCurrentWindow();
    const sync = () =>
      void native
        .isMaximized()
        .then((value) => {
          if (!disposed) setMaximized(value);
        })
        .catch(() => undefined);
    sync();
    void native
      .onResized(sync)
      .then((unlisten) => {
        if (disposed) unlisten();
        else off = unlisten;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      off?.();
    };
  }, [companion]);
  return (
    <header
      data-tauri-drag-region
      className={cn(
        "drag-region app-titlebar flex shrink-0 items-center gap-2 border-b border-border/60 px-3 select-none",
        companion ? "h-11" : "h-12",
      )}
    >
      {companion ? (
        <div className="no-drag flex items-center gap-1">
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
        <div data-tauri-drag-region className="flex w-[216px] shrink-0 items-center gap-2.5">
          <img
            src={appIcon}
            alt=""
            draggable={false}
            className="pointer-events-none size-7 rounded-lg"
          />
          <span data-tauri-drag-region className="text-[13px] font-semibold tracking-tight">
            Helios AI
          </span>
          <TooltipIconButton
            tooltip="Conversations"
            aria-expanded={navigationOpen}
            className={cn(iconButton, "ml-auto")}
            onClick={onToggleHistory}
          >
            <History />
          </TooltipIconButton>
        </div>
      )}
      <div
        data-tauri-drag-region
        className="min-w-0 flex-1 truncate text-center text-xs text-muted-foreground"
      >
        {title}
      </div>
      <div className="no-drag flex shrink-0 items-center gap-1">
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
              className={cn(iconButton, alwaysOnTop && "bg-accent text-accent-foreground")}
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
            <TooltipIconButton
              tooltip="Hide (keeps running in the tray)"
              className={iconButton}
              onClick={() => safe(hideCurrentWindow())}
            >
              <X />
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
            <TooltipIconButton
              tooltip="Minimize"
              className={cn(iconButton, "h-9 w-10")}
              onClick={() => safe(minimizeMain())}
            >
              <Minus />
            </TooltipIconButton>
            <TooltipIconButton
              tooltip={maximized ? "Restore" : "Maximize"}
              className={cn(iconButton, "h-9 w-10")}
              onClick={() => safe(maximized ? restoreMain() : maximizeMain())}
            >
              {maximized ? <Minimize /> : <Maximize2 />}
            </TooltipIconButton>
            <TooltipIconButton
              tooltip="Close window"
              className={cn(iconButton, "h-9 w-10 hover:bg-destructive hover:text-white")}
              onClick={() => safe(hideCurrentWindow())}
            >
              <X />
            </TooltipIconButton>
          </>
        )}
      </div>
    </header>
  );
}
