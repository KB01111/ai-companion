import { useAui, useAuiState } from "@assistant-ui/react";
import { FolderOpenIcon as FolderOpen } from "@phosphor-icons/react/dist/csr/FolderOpen";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { XIcon as X } from "@phosphor-icons/react/dist/csr/X";
import { useState } from "react";

import { Button } from "@/components/ui/button";
import { ComposerTool } from "./ComposerMoreMenu";
import { putConversation, useConversation } from "@/features/conversations/conversation-store";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";
import { resolveThreadOwner } from "@/runtime/thread-owner";

function folderName(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/**
 * Picks the folder the assistant's file tools may use. The native dialog is opened by the
 * backend, so this component never handles an arbitrary path.
 */
export function WorkspaceButton() {
  const aui = useAui();
  const conversationId = useAuiState((s) => s.threadListItem.remoteId);
  const conversation = useConversation(conversationId);
  const [busy, setBusy] = useState(false);
  const path = conversation?.workspacePath ?? null;

  async function pick() {
    setBusy(true);
    try {
      // A workspace belongs to a conversation, so create it first if this is a new chat.
      const id = await resolveThreadOwner(aui, conversationId);
      const updated = await api.pickWorkspace(id);
      if (updated) putConversation(updated);
    } catch (error) {
      notify("error", errorMessage(error));
    } finally {
      setBusy(false);
    }
  }

  async function clear() {
    if (!conversationId) return;
    try {
      putConversation(await api.clearWorkspace(conversationId));
    } catch (error) {
      notify("error", errorMessage(error));
    }
  }

  // Without a folder this is an item in the "+" menu; once chosen, the folder stays visible as a
  // chip in the composer, since it changes what the assistant may touch.
  if (!path) {
    return (
      <ComposerTool
        label="Choose workspace folder"
        menuLabel="Use a folder…"
        title="Choose a folder the assistant may read and, with your approval, write to"
        disabled={busy}
        icon={
          busy ? (
            <Loader2 className="size-4 animate-spin motion-reduce:animate-none" />
          ) : (
            <FolderOpen className="size-4" />
          )
        }
        onClick={() => void pick()}
      />
    );
  }

  return (
    <span className="composer-chip no-drag inline-flex items-center rounded-full">
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="h-7 max-w-[10rem] gap-1.5 rounded-full px-2.5 text-xs font-normal text-muted-foreground hover:text-foreground"
        title={path}
        aria-label={`Workspace folder: ${path}. Change`}
        disabled={busy}
        onClick={() => void pick()}
      >
        {busy ? (
          <Loader2 className="size-3.5 animate-spin motion-reduce:animate-none" />
        ) : (
          <FolderOpen className="size-3.5 shrink-0" />
        )}
        <span className="truncate">{folderName(path)}</span>
      </Button>
      <Button
        type="button"
        variant="ghost"
        size="icon"
        className="size-6 rounded-full text-muted-foreground"
        aria-label="Remove workspace folder"
        title="Remove workspace folder"
        onClick={() => void clear()}
      >
        <X className="size-3" />
      </Button>
    </span>
  );
}
