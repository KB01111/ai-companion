import { useLayoutEffect, useRef, useState } from "react";
import { useAui, useAuiState } from "@assistant-ui/react";
import type { AgentProfileId } from "@/bindings";
import { putConversation, useConversation } from "@/features/conversations/conversation-store";
import { api, errorMessage } from "@/lib/tauri";

/** Profiles select independent conversations; a running conversation keeps its original owner. */
export function ProfileSelector() {
  const localId = useAuiState((s) => s.threadListItem.id);
  return <ThreadProfileSelector key={localId} />;
}

function ThreadProfileSelector() {
  const aui = useAui();
  const remoteId = useAuiState((s) => s.threadListItem.remoteId);
  const conversation = useConversation(remoteId);
  const active = useRef(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string>();
  useLayoutEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);

  const profile = conversation?.profileId ?? "personal";
  async function select(next: AgentProfileId) {
    if (busy || next === profile) return;
    setBusy(true);
    setFailure(undefined);
    try {
      const selected = await api.selectProfileConversation(next, remoteId ?? null);
      if (!active.current) return;
      putConversation(selected);
      aui.threads().switchToThread(selected.id);
    } catch (error) {
      if (active.current) setFailure(errorMessage(error));
    } finally {
      if (active.current) setBusy(false);
    }
  }

  return (
    <div className="relative flex items-center">
      <select
        aria-label="Profile"
        value={profile}
        disabled={busy}
        onChange={(event) => void select(event.target.value as AgentProfileId)}
        className="h-7 max-w-24 rounded-md border-0 bg-transparent px-1 text-xs text-muted-foreground outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
      >
        <option value="personal">Personal</option>
        <option value="coding">Coding</option>
      </select>
      {failure && (
        <span
          role="alert"
          className="absolute bottom-full left-0 z-20 mb-2 w-64 rounded-md bg-popover p-2 text-xs text-destructive shadow-md"
        >
          {failure}
        </span>
      )}
    </div>
  );
}
