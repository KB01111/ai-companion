import { useEffect, useState, type ComponentProps, type ReactNode } from "react";
import { ArrowUpRightIcon as ArrowUpRight } from "@phosphor-icons/react/dist/csr/ArrowUpRight";
import { CircleIcon as Circle } from "@phosphor-icons/react/dist/csr/Circle";
import { LightningIcon } from "@phosphor-icons/react/dist/csr/Lightning";
import { GearSixIcon as Settings } from "@phosphor-icons/react/dist/csr/GearSix";
import { PuzzlePieceIcon as Puzzle } from "@phosphor-icons/react/dist/csr/PuzzlePiece";
import { SidebarSimpleIcon } from "@phosphor-icons/react/dist/csr/SidebarSimple";
import { ThreadList, ThreadListNew } from "@/components/assistant-ui/elements/thread-list.aui";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import {
  openSettings,
  closeSettings,
  useSettingsDialog,
} from "@/features/window-controls/window-state";
import {
  openWorkspacePage,
  useWorkspacePage,
  workspacePageIds,
  workspacePages,
  workspacePageStore,
} from "@/features/workspace/workspace-page";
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

/**
 * The main window's one navigation column. Top: start a conversation and find one. Middle: the
 * history. Bottom: the places that are not a conversation (pages, plugins, settings). Collapsed,
 * the same rows shrink to icons with their names in tooltips, so nothing moves between modes.
 */
export function WorkspaceSidebar({ collapsed, onToggleCollapsed }: WorkspaceSidebarProps) {
  const providers = useProviders();
  const configured = providers.filter((p) => p.hasKey).length;
  const { shortcut } = useSettings();
  const settings = useSettingsDialog();
  const page = useWorkspacePage();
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
  const toggle = (
    <IconAction
      collapsed={collapsed}
      label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
      aria-expanded={!collapsed}
      onClick={onToggleCollapsed}
    >
      <SidebarSimpleIcon />
    </IconAction>
  );
  return (
    <TooltipProvider delayDuration={150}>
      <aside
        aria-label="Conversation navigation"
        data-collapsed={collapsed}
        className="workspace-sidebar group/sidebar flex h-full w-full shrink-0 flex-col overflow-hidden border-r border-border/50 bg-(--veil-side)"
      >
        <div
          className={cn(
            "flex shrink-0 gap-1 px-2 pt-2",
            collapsed ? "flex-col items-stretch pb-0.5" : "items-center pb-1",
          )}
        >
          {collapsed ? (
            toggle
          ) : (
            <>
              <div
                className="min-w-0 flex-1"
                onClick={() => {
                  closeSettings();
                  workspacePageStore.set("chat");
                }}
              >
                <ThreadListNew
                  aria-label="New conversation"
                  className="w-full motion-reduce:transition-none"
                />
              </div>
              {toggle}
            </>
          )}
        </div>
        <div
          className="min-h-0 flex-1 overflow-x-hidden overflow-y-auto px-2 pb-3"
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
          <ThreadList collapsed={collapsed} onExpand={onToggleCollapsed} hideNew={!collapsed} />
        </div>
        <nav aria-label="Workspace pages" className="sidebar-places flex flex-col gap-0.5 p-2">
          {/* Only worth a row while it asks for something; once connected it is just noise. */}
          {!configured && (
            <SidebarRow
              collapsed={collapsed}
              label="Connect a provider"
              icon={<Circle weight="fill" className="text-warning" />}
              onClick={() => openSettings("providers")}
            />
          )}
          {workspacePageIds
            .filter((id) => id !== "chat")
            .map((id) => {
              const { label, icon: Icon } = workspacePages[id];
              return (
                <SidebarRow
                  key={id}
                  collapsed={collapsed}
                  label={label}
                  icon={<Icon />}
                  active={!settings.open && page === id}
                  onClick={() => openWorkspacePage(id)}
                />
              );
            })}
          <SidebarRow
            collapsed={collapsed}
            label="Plugins"
            icon={<Puzzle />}
            active={onPlugins}
            onClick={() => openSettings("plugins")}
          />
          <div
            className={cn(
              "sidebar-footer mt-1 flex gap-0.5 border-t border-border/50 pt-2",
              collapsed ? "flex-col" : "items-center",
            )}
          >
            <SidebarRow
              collapsed={collapsed}
              label="Settings"
              icon={<Settings />}
              active={settings.open && !onPlugins}
              className={collapsed ? undefined : "flex-1"}
              onClick={() => openSettings()}
            />
            <IconAction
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
            </IconAction>
            <IconAction
              collapsed={collapsed}
              label="Commands"
              shortcut={PALETTE_SHORTCUT}
              onClick={openPalette}
            >
              {/* Not the Mac ⌘ glyph: this is a Windows app, and the palette runs quick actions. */}
              <LightningIcon />
            </IconAction>
          </div>
        </nav>
      </aside>
    </TooltipProvider>
  );
}

/** A labelled navigation row that shrinks to its icon (name in a tooltip) when collapsed. */
function SidebarRow({
  collapsed,
  label,
  icon,
  active = false,
  className,
  ...props
}: ComponentProps<typeof Button> & {
  collapsed: boolean;
  label: string;
  icon: ReactNode;
  active?: boolean;
}) {
  const [tooltipOpen, setTooltipOpen] = useState(false);
  return (
    <Tooltip open={collapsed && tooltipOpen} onOpenChange={setTooltipOpen}>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          aria-label={label}
          aria-current={active ? "page" : undefined}
          data-slot="sidebar-row"
          className={cn("sidebar-row", className)}
          {...props}
        >
          {icon}
          <span aria-hidden={collapsed} className="sidebar-label min-w-0 flex-1 truncate text-left">
            {label}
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

/** A square icon button; its name (and shortcut, when it has one) lives in the tooltip. */
function IconAction({
  collapsed,
  label,
  shortcut,
  children,
  className,
  ...props
}: ComponentProps<typeof Button> & {
  collapsed: boolean;
  label: string;
  shortcut?: string | undefined;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          aria-label={label}
          data-slot="sidebar-icon"
          className={cn("sidebar-icon", className)}
          {...props}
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
