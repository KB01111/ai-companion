import { useAui, useAuiState } from "@assistant-ui/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { handleChatShortcut } from "@/features/conversations/chat-shortcuts";
import { settingsStore, updateSettings, useSettings } from "@/features/settings/settings-store";
import { CompanionThread } from "@/components/chat/CompanionThread";
import { ConversationDrawer } from "@/features/conversations/ConversationDrawer";
import { NoticeHost } from "@/features/notices/NoticeHost";
import { SettingsDialog } from "@/features/settings/SettingsDialog";
import { CommandPalette, type PaletteActions } from "@/features/command-palette/CommandPalette";
import { Keys } from "@/features/shortcuts/Keys";
import { SHORTCUT_GROUPS } from "@/features/shortcuts/shortcuts";
import {
  closeSettings,
  openSettings,
  useSettingsDialog,
} from "@/features/window-controls/window-state";
import { windowRole } from "@/features/window-controls/window-role";
import { useWindowChrome } from "@/features/window-controls/use-window-chrome";
import { AuroraBackground } from "@/graphics/AuroraBackground";
import { useAgentVisual } from "@/graphics/agent-state";
import { cn } from "@/lib/utils";
import { errorMessage } from "@/lib/tauri";
import { notify } from "@/features/notices/notice-store";
import { CapabilityJobs } from "@/runtime/CapabilityJobs";
import { ScheduledWork } from "@/runtime/ScheduledWork";
import { CompanionBarDismiss, CompanionBarGrip, CompanionPresentationButton } from "./CompanionBar";
import { OPEN_RECENT_CHATS, useCompanionBar } from "./use-companion-bar";
import { Titlebar } from "./Titlebar";
import { WorkspaceSidebar } from "./WorkspaceSidebar";
import { DevopsSync } from "@/features/devops/use-devops-thread";
import { WorkspacePageHost } from "@/features/workspace/WorkspacePageHost";
import {
  openWorkspacePage,
  useWorkspacePage,
  workspacePageStore,
} from "@/features/workspace/workspace-page";

/**
 * Publishes the real agent state on the window as `data-agent`, so the chrome (the current line
 * under the titlebar) follows the same events as the rain. A leaf component: a state change
 * re-renders nothing else.
 */
function AgentStateMarker() {
  const agent = useAgentVisual();
  useEffect(() => {
    const root = document.documentElement;
    root.dataset.agent = agent;
    return () => {
      delete root.dataset.agent;
    };
  }, [agent]);
  return null;
}

/** The companion's empty-conversation bar; a leaf so its state re-renders nothing else. */
function CompanionBarController() {
  useCompanionBar();
  return null;
}

/** Layout changes never replace the thread: its editor, draft and active run stay mounted. */
export function Shell() {
  const aui = useAui();
  const companion = windowRole() === "companion";
  const chrome = useWindowChrome();
  const { open: settingsOpen } = useSettingsDialog();
  const workspacePage = useWorkspacePage();
  // A workspace page covers the thread without unmounting it, exactly as settings does.
  const pageOpen = !companion && !settingsOpen && workspacePage !== "chat";
  const title = useAuiState((s) => s.threadListItem.title);
  const remoteId = useAuiState((s) => s.threadListItem.remoteId);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [historyOrigin, setHistoryOrigin] = useState<"pill" | "search" | "toggle">("toggle");
  useEffect(() => {
    if (!companion) return;
    const showRecent = () => {
      setHistoryOrigin("pill");
      setHistoryOpen(true);
    };
    window.addEventListener(OPEN_RECENT_CHATS, showRecent);
    return () => window.removeEventListener(OPEN_RECENT_CHATS, showRecent);
  }, [companion]);
  const sidebar = useRef<HTMLDivElement>(null);
  const pendingSidebarSearchFocus = useRef(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const { textSize, sidebarCollapsed } = useSettings();
  const focusSidebarSearch = useCallback(() => {
    sidebar.current
      ?.querySelector<HTMLInputElement>('[data-slot="aui_thread-list-search"] input')
      ?.focus();
  }, []);
  useEffect(() => {
    if (sidebarCollapsed || !pendingSidebarSearchFocus.current) return;
    pendingSidebarSearchFocus.current = false;
    if (window.matchMedia("(min-width: 960px)").matches) focusSidebarSearch();
  }, [sidebarCollapsed, focusSidebarSearch]);
  const setSidebarCollapsed = useCallback((collapsed: boolean) => {
    void updateSettings({ sidebarCollapsed: collapsed }).catch((error: unknown) =>
      notify("error", errorMessage(error)),
    );
  }, []);
  const toggleSidebar = useCallback(() => {
    setSidebarCollapsed(!settingsStore.get().sidebarCollapsed);
  }, [setSidebarCollapsed]);
  const newConversation = useCallback(() => {
    closeSettings();
    workspacePageStore.set("chat");
    void aui.threads().switchToNewThread();
    setHistoryOpen(false);
  }, [aui]);
  const toggleHistory = useCallback(() => {
    setHistoryOrigin("toggle");
    if (!companion && window.matchMedia("(min-width: 960px)").matches) toggleSidebar();
    else setHistoryOpen((v) => !v);
  }, [companion, toggleSidebar]);
  const searchConversations = useCallback(() => {
    if (!companion && window.matchMedia("(min-width: 960px)").matches) {
      if (sidebarCollapsed) {
        pendingSidebarSearchFocus.current = true;
        setSidebarCollapsed(false);
      } else focusSidebarSearch();
    } else {
      setHistoryOrigin("search");
      setHistoryOpen(true);
    }
  }, [companion, focusSidebarSearch, setSidebarCollapsed, sidebarCollapsed]);
  // The main window has a Shortcuts page; the companion has no settings view, so it gets a dialog.
  const showShortcuts = useCallback(() => {
    if (companion) setHelpOpen(true);
    else openSettings("shortcuts");
  }, [companion]);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) =>
      handleChatShortcut(event, {
        newChat: newConversation,
        sidebar: toggleHistory,
        composer: () => {
          closeSettings();
          workspacePageStore.set("chat");
          setHistoryOpen(false);
          requestAnimationFrame(() =>
            document.querySelector<HTMLTextAreaElement>(".aui-composer-input")?.focus(),
          );
        },
        search: searchConversations,
        help: showShortcuts,
      });
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [newConversation, searchConversations, showShortcuts, toggleHistory]);
  const paletteActions = useMemo<PaletteActions>(
    () => ({
      newConversation,
      searchConversations,
      toggleSidebar: toggleHistory,
      showShortcuts,
      openPage: openWorkspacePage,
    }),
    [newConversation, searchConversations, showShortcuts, toggleHistory],
  );
  return (
    <div
      data-window-role={companion ? "companion" : "main"}
      data-window-active={chrome.focused}
      data-window-maximized={chrome.maximized}
      data-text-size={textSize ? "custom" : "default"}
      className="app-window relative flex h-full flex-col overflow-hidden bg-background"
      style={{ "--chat-text-size": textSize ? `${textSize}px` : undefined } as React.CSSProperties}
    >
      {/* The companion is glass over the desktop; the aurora belongs to the workspace. */}
      {!companion && <AuroraBackground />}
      <AgentStateMarker />
      {!companion && <DevopsSync />}
      {companion && <CompanionBarController />}
      {companion && (
        <>
          <CompanionBarGrip />
          <CompanionPresentationButton className="companion-bar-expand" />
          <CompanionBarDismiss />
        </>
      )}
      <div className="relative z-10 flex min-h-0 flex-1 flex-col">
        <Titlebar
          maximized={chrome.maximized}
          title={title || "New conversation"}
          conversationId={remoteId}
          onToggleHistory={toggleHistory}
          onNewConversation={newConversation}
          navigationOpen={companion ? historyOpen : !sidebarCollapsed || historyOpen}
        />
        <div className="app-window-jobs shrink-0 max-h-[32vh] overflow-y-auto">
          <CapabilityJobs />
          <ScheduledWork />
        </div>
        <div className="flex min-h-0 flex-1">
          {!companion && (
            <div
              ref={sidebar}
              data-sidebar-collapsed={sidebarCollapsed}
              className={cn(
                "workspace-sidebar-frame hidden shrink-0 overflow-hidden min-[960px]:block",
                sidebarCollapsed ? "w-14" : "w-64",
              )}
            >
              <WorkspaceSidebar collapsed={sidebarCollapsed} onToggleCollapsed={toggleSidebar} />
            </div>
          )}
          <div className={cn("flex min-w-0 flex-1 flex-col", !companion && "bg-(--veil-main)")}>
            <main
              data-selectable
              className={cn("min-h-0 flex-1", !companion && (settingsOpen || pageOpen) && "hidden")}
              aria-hidden={!companion && (settingsOpen || pageOpen)}
            >
              <CompanionThread />
            </main>
            {!companion && <SettingsDialog />}
            {!companion && !settingsOpen && <WorkspacePageHost />}
          </div>
        </div>
      </div>
      <ConversationDrawer
        open={historyOpen}
        focusSearch={historyOrigin === "search"}
        returnToComposer={historyOrigin === "pill"}
        onClose={() => setHistoryOpen(false)}
      />
      <NoticeHost />
      <CommandPalette actions={paletteActions} />
      <Dialog open={helpOpen} onOpenChange={setHelpOpen}>
        <DialogContent aria-describedby={undefined}>
          <DialogTitle>Keyboard shortcuts</DialogTitle>
          <dl className="grid grid-cols-[auto_1fr] items-center gap-x-4 gap-y-2 text-sm">
            {SHORTCUT_GROUPS.flatMap((group) => group.items).map(({ keys, label }) => (
              <div key={keys} className="contents">
                <dt>
                  <Keys keys={keys} />
                </dt>
                <dd>{label}</dd>
              </div>
            ))}
          </dl>
          <p className="text-xs text-muted-foreground">
            Ctrl+N, Ctrl+K and Ctrl+L also work from the chat message field. Shortcuts leave other
            forms, text editors and open menus or dialogs alone.
          </p>
        </DialogContent>
      </Dialog>
    </div>
  );
}
