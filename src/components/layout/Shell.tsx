import { useAui, useAuiState } from "@assistant-ui/react";
import { useCallback, useState } from "react";

import { CompanionThread } from "@/components/chat/CompanionThread";
import { ConversationDrawer } from "@/features/conversations/ConversationDrawer";
import { NoticeHost } from "@/features/notices/NoticeHost";
import { SettingsDialog } from "@/features/settings/SettingsDialog";
import { useSettings } from "@/features/settings/settings-store";
import { windowRole } from "@/features/window-controls/window-role";
import { AuroraBackground } from "@/graphics/AuroraBackground";

import { Titlebar } from "./Titlebar";

/**
 * The window's single layout. Panel and expanded are two sizes of the same mounted thread, so
 * the draft in the composer and the conversation survive switching between them.
 */
export function Shell() {
  const aui = useAui();
  const { presentation } = useSettings();
  const expanded = windowRole() === "main" || presentation === "expanded";
  const title = useAuiState((s) => s.threadListItem.title);
  const [historyOpen, setHistoryOpen] = useState(false);

  const newConversation = useCallback(() => {
    void aui.threads().switchToNewThread();
    setHistoryOpen(false);
  }, [aui]);

  return (
    <div className="relative h-full overflow-hidden bg-background">
      <AuroraBackground />
      <div className="relative z-10 flex h-full min-h-0 flex-col">
        <Titlebar
          title={title || "New conversation"}
          expanded={expanded}
          className="h-9"
          onToggleHistory={() => setHistoryOpen((v) => !v)}
          onNewConversation={newConversation}
        />
        <main className="min-h-0 flex-1" data-selectable>
          <CompanionThread />
        </main>
      </div>
      <ConversationDrawer open={historyOpen} onClose={() => setHistoryOpen(false)} />
      <NoticeHost />
      <SettingsDialog />
    </div>
  );
}
