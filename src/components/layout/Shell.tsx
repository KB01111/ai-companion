import { useAui, useAuiState } from "@assistant-ui/react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { handleChatShortcut } from "@/features/conversations/chat-shortcuts";
import { useSettings } from "@/features/settings/settings-store";
import { CompanionThread } from "@/components/chat/CompanionThread";
import { ConversationDrawer } from "@/features/conversations/ConversationDrawer";
import { NoticeHost } from "@/features/notices/NoticeHost";
import { SettingsDialog } from "@/features/settings/SettingsDialog";
import { closeSettings, useSettingsDialog } from "@/features/window-controls/window-state";
import { windowRole } from "@/features/window-controls/window-role";
import { AuroraBackground } from "@/graphics/AuroraBackground";
import { cn } from "@/lib/utils";
import { Titlebar } from "./Titlebar";
import { WorkspaceSidebar } from "./WorkspaceSidebar";

/** Layout changes never replace the thread: its editor, draft and active run stay mounted. */
export function Shell() {
  const aui = useAui();
  const companion = windowRole() === "companion";
  const { open: settingsOpen } = useSettingsDialog();
  const title = useAuiState((s) => s.threadListItem.title);
  const remoteId = useAuiState((s) => s.threadListItem.remoteId);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [historySearch, setHistorySearch] = useState(false);
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const sidebar = useRef<HTMLDivElement>(null);
  const [helpOpen, setHelpOpen] = useState(false);
  const { textSize } = useSettings();
  const newConversation = useCallback(() => {
    closeSettings();
    void aui.threads().switchToNewThread();
    setHistoryOpen(false);
  }, [aui]);
  const toggleHistory = useCallback(() => {
    setHistorySearch(false);
    if (!companion && window.matchMedia("(min-width: 960px)").matches) setSidebarOpen((v) => !v);
    else setHistoryOpen((v) => !v);
  }, [companion]);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) =>
      handleChatShortcut(event, {
        newChat: newConversation,
        sidebar: toggleHistory,
        composer: () => {
          closeSettings();
          setHistoryOpen(false);
          requestAnimationFrame(() =>
            document.querySelector<HTMLTextAreaElement>(".aui-composer-input")?.focus(),
          );
        },
        search: () => {
          if (!companion && window.matchMedia("(min-width: 960px)").matches) {
            setSidebarOpen(true);
            requestAnimationFrame(() =>
              sidebar.current
                ?.querySelector<HTMLInputElement>('[data-slot="aui_thread-list-search"] input')
                ?.focus(),
            );
          } else {
            setHistorySearch(true);
            setHistoryOpen(true);
          }
        },
        help: () => setHelpOpen(true),
      });
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [companion, newConversation, toggleHistory]);
  return (
    <div
      data-window-role={companion ? "companion" : "main"}
      data-text-size={textSize ? "custom" : "default"}
      className="relative flex h-full flex-col overflow-hidden bg-background"
      style={{ "--chat-text-size": textSize ? `${textSize}px` : undefined } as React.CSSProperties}
    >
      <AuroraBackground />
      <div className="relative z-10 flex min-h-0 flex-1 flex-col">
        <Titlebar
          title={title || "New conversation"}
          conversationId={remoteId}
          onToggleHistory={toggleHistory}
          onNewConversation={newConversation}
          navigationOpen={companion ? historyOpen : sidebarOpen || historyOpen}
        />
        <div className="flex min-h-0 flex-1">
          {!companion && (
            <div
              ref={sidebar}
              data-sidebar-open={sidebarOpen}
              className={cn("hidden", sidebarOpen && "min-[960px]:block")}
            >
              <WorkspaceSidebar />
            </div>
          )}
          <div className="flex min-w-0 flex-1 flex-col bg-background/90">
            <main
              data-selectable
              className={cn("min-h-0 flex-1", !companion && settingsOpen && "hidden")}
              aria-hidden={!companion && settingsOpen}
            >
              <CompanionThread />
            </main>
            {!companion && <SettingsDialog />}
          </div>
        </div>
      </div>
      <ConversationDrawer
        open={historyOpen}
        focusSearch={historySearch}
        onClose={() => setHistoryOpen(false)}
      />
      <NoticeHost />
      <Button
        variant="ghost"
        size="sm"
        className="absolute bottom-0 right-1 z-20 h-5 px-1 text-[10px] text-muted-foreground"
        aria-label="Keyboard shortcuts"
        onClick={() => setHelpOpen(true)}
      >
        Shortcuts
      </Button>
      <Dialog open={helpOpen} onOpenChange={setHelpOpen}>
        <DialogContent aria-describedby={undefined}>
          <DialogTitle>Keyboard shortcuts</DialogTitle>
          <dl className="grid grid-cols-2 gap-2 text-sm">
            {[
              ["Ctrl+N", "New chat"],
              ["Ctrl+K", "Search conversations"],
              ["Ctrl+L", "Focus message"],
              ["Ctrl+B", "Toggle sidebar"],
              ["Ctrl+/", "Shortcut help"],
            ].map(([key, label]) => (
              <div key={key} className="contents">
                <dt>
                  <kbd>{key}</kbd>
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
