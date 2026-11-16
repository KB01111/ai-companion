import { useEffect, useState, type ComponentProps, type ReactNode } from "react";
import { ArrowUpRightIcon as ArrowUpRight } from "@phosphor-icons/react/dist/csr/ArrowUpRight";
import { CircleIcon as Circle } from "@phosphor-icons/react/dist/csr/Circle";
import { CommandIcon } from "@phosphor-icons/react/dist/csr/Command";
import { GearSixIcon as Settings } from "@phosphor-icons/react/dist/csr/GearSix";
import { PuzzlePieceIcon as Puzzle } from "@phosphor-icons/react/dist/csr/PuzzlePiece";
import { SidebarSimpleIcon } from "@phosphor-icons/react/dist/csr/SidebarSimple";
import { ThreadList } from "@/components/assistant-ui/elements/thread-list.aui";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import {
  openSettings,
  closeSettings,
  useSettingsDialog,
} from "@/features/window-controls/window-state";
import { useProviders } from "@/features/settings/providers-store";
import { useSettings } from "@/features/settings/settings-store";
import { api, errorMessage } from "@/lib/tauri";
import { notify } from "@/features/notices/notice-store";
import { openPalette } from "@/features/command-palette/palette-store";
import { PALETTE_SHORTCUT } from "@/features/shortcuts/shortcuts";

interface WorkspaceSidebarProps {
  collapsed: boolean;
  onToggleCollapsed: () => void;
}

export function WorkspaceSidebar({ collapsed, onToggleCollapsed }: WorkspaceSidebarProps) {
  const providers = useProviders();
  const configured = providers.filter((p) => p.hasKey).length;
  const { shortcut } = useSettings();
  const settings = useSettingsDialog();
  const onPlugins = settings.open && settings.section === "plugins";
  const [activeShortcut, setActiveShortcut] = useState<string>();
  const providerStatus = configured
    ? `${configured} provider${configured === 1 ? "" : "s"} configured`
    : "Connect a provider";
  useEffect(() => {
    let disposed = false;
    void api
      .getAppInfo()
      .then((info) => {
        if (!disposed) setActiveShortcut(info.shortcut.active ?? undefined);
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
    };
  }, [shortcut]);
  return (
    <TooltipProvider delayDuration={150}>
      <aside
        aria-label="Conversation navigation"
        data-collapsed={collapsed}
        className="workspace-sidebar group/sidebar flex h-full w-full shrink-0 flex-col overflow-hidden border-r border-border/70 bg-(--veil-side)"
      >
        <div className="flex h-12 shrink-0 items-center px-2">
          <SidebarAction
            collapsed={collapsed}
            label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
            icon={<SidebarSimpleIcon className="size-4 text-muted-foreground" />}
            aria-expanded={!collapsed}
            onClick={onToggleCollapsed}
          >
            Conversations
          </SidebarAction>
        </div>
        <div
          className="min-h-0 flex-1 overflow-x-hidden overflow-y-auto px-2 pb-4"
          onClick={(e) => {
            if (
              (e.target as HTMLElement).closest(
                '[data-slot="aui_thread-list-item-trigger"],[data-slot="aui_thread-list-new"]',
              )
            )
              closeSettings();
          }}
        >
          <ThreadList collapsed={collapsed} onExpand={onToggleCollapsed} />
        </div>
        <div className="space-y-1 border-t border-border/70 p-2">
          <SidebarAction
            collapsed={collapsed}
            label={providerStatus}
            className="text-xs text-muted-foreground"
            onClick={() => openSettings("providers")}
            icon={
              <Circle
                className={
                  configured ? "size-4 fill-success text-success" : "size-4 text-muted-foreground"
                }
              />
            }
          >
            {providerStatus}
          </SidebarAction>
          <SidebarAction
            collapsed={collapsed}
            label="Open companion"
            icon={<ArrowUpRight className="size-4 text-muted-foreground" />}
            onClick={() =>
              void Promise.resolve(api.showCompanion()).catch((e: unknown) =>
                notify("error", errorMessage(e)),
              )
            }
          >
            <span className="flex-1 text-left">Open companion</span>
            {activeShortcut && (
              <kbd className="rounded-md border bg-background/60 px-1.5 py-0.5 text-[10px] text-muted-foreground">
                {activeShortcut}
              </kbd>
            )}
          </SidebarAction>
          <SidebarAction
            collapsed={collapsed}
            label="Commands"
            icon={<CommandIcon className="size-4 text-muted-foreground" />}
            onClick={openPalette}
          >
            <span className="flex-1 text-left">Commands</span>
            <kbd className="rounded-md border bg-background/60 px-1.5 py-0.5 text-[10px] text-muted-foreground">
              {PALETTE_SHORTCUT}
            </kbd>
          </SidebarAction>
          <SidebarAction
            collapsed={collapsed}
            label="Plugins"
            icon={<Puzzle className="size-4 text-muted-foreground" />}
            variant={onPlugins ? "secondary" : "ghost"}
            onClick={() => openSettings("plugins")}
          >
            Plugins
          </SidebarAction>
          <SidebarAction
            collapsed={collapsed}
            label="Settings"
            icon={<Settings className="size-4 text-muted-foreground" />}
            variant={settings.open && !onPlugins ? "secondary" : "ghost"}
            onClick={() => openSettings()}
          >
            Settings
          </SidebarAction>
        </div>
      </aside>
    </TooltipProvider>
  );
}

function SidebarAction({
  collapsed,
  label,
  icon,
  children,
  className,
  ...props
}: ComponentProps<typeof Button> & { collapsed: boolean; label: string; icon: ReactNode }) {
  const [tooltipOpen, setTooltipOpen] = useState(false);
  return (
    <Tooltip open={collapsed && tooltipOpen} onOpenChange={setTooltipOpen}>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          aria-label={label}
          className={cn(
            "h-10 w-full justify-start gap-0 overflow-hidden px-3 text-[13px] motion-reduce:transition-none",
            className,
          )}
          {...props}
        >
          {icon}
          <span
            aria-hidden={collapsed}
            className="sidebar-label ml-2.5 flex min-w-0 flex-1 items-center gap-1.5 overflow-hidden text-left"
          >
            {children}
          </span>
        </Button>
      </TooltipTrigger>
      {collapsed && (
        <TooltipContent side="right" sideOffset={8} className="motion-reduce:animate-none">
          {label}
        </TooltipContent>
      )}
    </Tooltip>
  );
}
