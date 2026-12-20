import { CaretDownIcon } from "@phosphor-icons/react/dist/csr/CaretDown";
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
        // Same pill, weight and caret as the model picker beside it in the composer.
        className="h-7 max-w-28 appearance-none rounded-full border-0 bg-transparent ps-2.5 pe-5.5 text-xs font-medium text-muted-foreground outline-none transition-colors hover:bg-accent hover:text-foreground focus-ring disabled:opacity-50 dark:hover:bg-accent/50"
      >
        <option value="personal">Personal</option>
        <option value="coding">Coding</option>
      </select>
      <CaretDownIcon
        aria-hidden
        className="pointer-events-none absolute end-2 size-3 text-muted-foreground opacity-60"
      />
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
