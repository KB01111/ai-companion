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
import { workspacePageStore } from "@/features/workspace/workspace-page";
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
        className="workspace-sidebar group/sidebar flex h-full w-full shrink-0 flex-col overflow-hidden border-r border-border/50 bg-(--veil-side)"
      >
        <div className="flex h-12 shrink-0 items-center px-2">
          <SidebarAction
            collapsed={collapsed}
            label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
            icon={<SidebarSimpleIcon className="size-4 text-muted-foreground" />}
            aria-expanded={!collapsed}
            className="font-medium"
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
            ) {
              closeSettings();
              workspacePageStore.set("chat");
            }
          }}
        >
          <ThreadList collapsed={collapsed} onExpand={onToggleCollapsed} />
        </div>
        <div className="space-y-1 border-t border-border/50 p-2">
          {/* Only worth a row while it asks for something; once connected it is just noise. */}
          {!configured && (
            <SidebarAction
              collapsed={collapsed}
              label="Connect a provider"
              className="text-muted-foreground"
              onClick={() => openSettings("providers")}
              icon={<Circle className="size-4 text-warning" />}
            >
              Connect a provider
            </SidebarAction>
          )}
          {/* The everyday destinations as one quiet row of icons; it wraps into a column in the
              icon rail. Names and shortcuts live in the tooltips. */}
          <div className="flex flex-wrap items-center gap-1">
            <FooterAction
              collapsed={collapsed}
              label="Open companion"
              shortcut={activeShortcut}
              onClick={() =>
                void Promise.resolve(api.showCompanion()).catch((e: unknown) =>
                  notify("error", errorMessage(e)),
                )
              }
            >
              <ArrowUpRight />
            </FooterAction>
            <FooterAction
              collapsed={collapsed}
              label="Commands"
              shortcut={PALETTE_SHORTCUT}
              onClick={openPalette}
            >
              <CommandIcon />
            </FooterAction>
            <FooterAction
              collapsed={collapsed}
              label="Plugins"
              active={onPlugins}
              onClick={() => openSettings("plugins")}
            >
              <Puzzle />
            </FooterAction>
            <FooterAction
              collapsed={collapsed}
              label="Settings"
              active={settings.open && !onPlugins}
              onClick={() => openSettings()}
            >
              <Settings />
            </FooterAction>
          </div>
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
            "h-9 w-full justify-start gap-0 overflow-hidden px-3 text-ui font-normal motion-reduce:transition-none",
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

function FooterAction({
  collapsed,
  label,
  shortcut,
  active = false,
  children,
  onClick,
}: {
  collapsed: boolean;
  label: string;
  shortcut?: string | undefined;
  active?: boolean;
  children: ReactNode;
  onClick: () => void;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          aria-label={label}
          aria-current={active ? "page" : undefined}
          className={cn(
            "size-9 rounded-full text-muted-foreground hover:text-foreground motion-reduce:transition-none [&_svg]:size-4",
            active && "bg-muted text-foreground",
          )}
          onClick={onClick}
        >
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent
        side={collapsed ? "right" : "top"}
        sideOffset={8}
        className="flex items-center gap-2 motion-reduce:animate-none"
      >
        {label}
        {shortcut && <kbd className="font-sans opacity-70">{shortcut}</kbd>}
      </TooltipContent>
    </Tooltip>
  );
}
