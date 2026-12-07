import { useAui, useAuiState } from "@assistant-ui/react";
import { FolderOpenIcon as FolderOpen } from "@phosphor-icons/react/dist/csr/FolderOpen";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { XIcon as X } from "@phosphor-icons/react/dist/csr/X";
import { useState } from "react";

import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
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

  return (
    <span className="no-drag inline-flex items-center">
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className={cn(
          "h-7 max-w-[10rem] gap-1.5 rounded-full text-xs font-normal text-muted-foreground hover:text-foreground",
          path ? "px-2.5" : "w-7 p-0",
        )}
        title={path ?? "Choose a folder the assistant may read and, with your approval, write to"}
        aria-label={path ? `Workspace folder: ${path}. Change` : "Choose workspace folder"}
        disabled={busy}
        onClick={() => void pick()}
      >
        {busy ? (
          <Loader2 className="size-3.5 animate-spin" />
        ) : (
          <FolderOpen className="size-3.5 shrink-0" />
        )}
        {path && <span className="truncate">{folderName(path)}</span>}
      </Button>
      {path && (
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
      )}
    </span>
  );
}
