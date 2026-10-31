import { useAui, useAuiState } from "@assistant-ui/react";
import { useCallback, useState } from "react";

import { CompactLauncher } from "@/components/chat/CompactLauncher";
import { CompanionThread } from "@/components/chat/CompanionThread";
import { ConversationDrawer } from "@/features/conversations/ConversationDrawer";
import { NoticeHost } from "@/features/notices/NoticeHost";
import { SettingsDialog } from "@/features/settings/SettingsDialog";
import { useSettings } from "@/features/settings/settings-store";
import { AuroraBackground } from "@/graphics/AuroraBackground";

import { Titlebar } from "./Titlebar";

/**
 * The window's single layout. Compact and expanded are two presentations of the same runtime, so
 * the draft in the composer and the conversation survive switching between them.
 */
export function Shell() {
  const aui = useAui();
  const { presentation } = useSettings();
  const expanded = presentation === "expanded";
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
          title={expanded ? title || "New conversation" : "AI Companion"}
          expanded={expanded}
          className={expanded ? "h-9" : "h-8"}
          onToggleHistory={() => setHistoryOpen((v) => !v)}
          onNewConversation={newConversation}
        />
        {expanded ? (
          <main key="expanded" className="animate-fade min-h-0 flex-1" data-selectable>
            <CompanionThread />
          </main>
        ) : (
          <div key="compact" className="animate-fade flex min-h-0 flex-1 flex-col">
            <CompactLauncher />
          </div>
        )}
      </div>
      <ConversationDrawer open={expanded && historyOpen} onClose={() => setHistoryOpen(false)} />
      <NoticeHost />
      <SettingsDialog />
    </div>
  );
}
