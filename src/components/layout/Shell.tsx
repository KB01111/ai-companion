import { useAui, useAuiState } from "@assistant-ui/react";
import { useCallback, useState } from "react";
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
  const newConversation = useCallback(() => {
    closeSettings();
    void aui.threads().switchToNewThread();
    setHistoryOpen(false);
  }, [aui]);
  return (
    <div
      data-window-role={companion ? "companion" : "main"}
      className="relative flex h-full flex-col overflow-hidden bg-background"
    >
      <AuroraBackground />
      <div className="relative z-10 flex min-h-0 flex-1 flex-col">
        <Titlebar
          title={title || "New conversation"}
          conversationId={remoteId}
          onToggleHistory={() => setHistoryOpen((v) => !v)}
          onNewConversation={newConversation}
        />
        <div className="flex min-h-0 flex-1">
          {!companion && (
            <div className="hidden min-[960px]:block">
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
      <ConversationDrawer open={historyOpen} onClose={() => setHistoryOpen(false)} />
      <NoticeHost />
    </div>
  );
}
