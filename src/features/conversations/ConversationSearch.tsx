import { useEffect, useRef, useState } from "react";
import { useAui, useAuiState } from "@assistant-ui/react";
import { CheckIcon as Check } from "@phosphor-icons/react/dist/csr/Check";
import { PencilSimpleIcon as Pencil } from "@phosphor-icons/react/dist/csr/PencilSimple";
import { TrashIcon as Trash2 } from "@phosphor-icons/react/dist/csr/Trash";
import type { ConversationPage, ConversationSummary } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api, errorMessage } from "@/lib/tauri";
import { cn } from "@/lib/utils";
import { putConversations } from "./conversation-store";
import { useStore } from "@/lib/store";
import { historyRevision } from "@/runtime/shared-state";

function SearchRow({
  conversation: c,
  onChanged,
  onDeleted,
  onRemoved,
}: {
  conversation: ConversationSummary;
  onChanged: (c: ConversationSummary) => void;
  onDeleted: (id: string) => void;
  onRemoved: (id: string) => void;
}) {
  const aui = useAui();
  const selected = useAuiState((s) => s.threadListItem.remoteId);
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState(c.title);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (editing) input.current?.select();
  }, [editing]);
  async function rename() {
    if (busy || !title.trim()) return;
    setBusy(true);
    setError("");
    try {
      await api.renameConversation(c.id, title.trim());
      onChanged({ ...c, title: title.trim() });
      setEditing(false);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  async function remove() {
    setBusy(true);
    setError("");
    try {
      await api.deleteConversation(c.id);
      onDeleted(c.id);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  async function archive() {
    setBusy(true);
    setError("");
    try {
      await api.setConversationArchived(c.id, !c.archived);
      onRemoved(c.id);
      await aui.threads().reload();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="group rounded-lg">
      <div
        className={cn(
          "flex min-h-9 items-center gap-0.5 rounded-lg hover:bg-muted",
          selected === c.id && "bg-muted",
        )}
      >
        {editing ? (
          <form
            className="flex min-w-0 flex-1 gap-1"
            onSubmit={(e) => {
              e.preventDefault();
              void rename();
            }}
          >
            <Input
              ref={input}
              autoFocus
              aria-label="Rename conversation"
              value={title}
              maxLength={120}
              disabled={busy}
              className="h-8 min-w-0 text-xs"
              onChange={(e) => setTitle(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.preventDefault();
                  setEditing(false);
                  setTitle(c.title);
                }
              }}
            />
            <Button
              size="icon"
              variant="ghost"
              className="size-8"
              type="submit"
              disabled={busy || !title.trim()}
              aria-label="Save conversation name"
            >
              <Check className="size-3.5" />
            </Button>
          </form>
        ) : (
          <>
            <Button
              variant="ghost"
              className="h-9 min-w-0 flex-1 justify-start truncate px-2.5 text-[13px] font-normal"
              aria-current={selected === c.id ? "page" : undefined}
              data-slot="aui_thread-list-item-trigger"
              onClick={() => void aui.threads().switchToThread(c.id)}
            >
              <span className="truncate">{c.title}</span>
            </Button>
            <div className="flex shrink-0 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
              <Button
                size="icon"
                variant="ghost"
                className="size-7"
                aria-label={`Rename ${c.title}`}
                disabled={busy}
                onClick={() => {
                  setTitle(c.title);
                  setEditing(true);
                }}
              >
                <Pencil className="size-3" />
              </Button>
              <Button
                size="icon"
                variant="ghost"
                className="size-7 text-muted-foreground hover:text-destructive"
                aria-label={`Delete ${c.title}`}
                disabled={busy}
                onClick={() => void remove()}
              >
                <Trash2 className="size-3" />
              </Button>
            </div>
          </>
        )}
      </div>
      {c.matchedExcerpt && (
        <p className="px-2.5 pb-1 text-xs text-muted-foreground">{c.matchedExcerpt}</p>
      )}
      <div className="flex gap-1 px-2">
        <Button
          size="sm"
          variant="ghost"
          className="h-6 px-1 text-[11px]"
          disabled={busy}
          onClick={() => void archive()}
        >
          {c.archived ? "Restore" : "Archive"}
        </Button>
        {!c.archived && (
          <Button
            size="sm"
            variant="ghost"
            className="h-6 px-1 text-[11px]"
            disabled={busy}
            onClick={() => {
              setBusy(true);
              setError("");
              void api
                .setConversationPinned(c.id, !c.pinned)
                .then(() => {
                  onChanged({ ...c, pinned: !c.pinned });
                  return aui.threads().reload();
                })
                .catch((e: unknown) => setError(errorMessage(e)))
                .finally(() => setBusy(false));
            }}
          >
            {c.pinned ? "Unpin" : "Pin"}
          </Button>
        )}
      </div>
      {error && (
        <p role="alert" className="px-2 py-1 text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}

/** Search has its own cursor and can open IDs outside the already-loaded history pages. */
export function ConversationSearch({
  query,
  archived = false,
}: {
  query: string;
  archived?: boolean;
}) {
  const revision = useStore(historyRevision);
  const generation = useRef(0);
  const [retry, setRetry] = useState(0);
  const [state, setState] = useState<
    ConversationPage & { query: string; loading: boolean; error: string }
  >({ query: "", conversations: [], nextCursor: null, loading: false, error: "" });
  useEffect(() => {
    const token = ++generation.current;
    const timer = window.setTimeout(() => {
      setState({ query, conversations: [], nextCursor: null, loading: true, error: "" });
      void (archived ? api.archivedConversationPage() : api.conversationPage(query))
        .then((page) => {
          if (generation.current !== token) return;
          putConversations(page.conversations);
          setState({ ...page, query, loading: false, error: "" });
        })
        .catch((e: unknown) => {
          if (generation.current === token)
            setState({
              query,
              conversations: [],
              nextCursor: null,
              loading: false,
              error: errorMessage(e),
            });
        });
    }, 200);
    return () => {
      generation.current = token + 1;
      window.clearTimeout(timer);
    };
  }, [query, archived, revision, retry]);
  async function more() {
    const token = generation.current;
    setState((s) => ({ ...s, loading: true, error: "" }));
    try {
      const page = await (archived
        ? api.archivedConversationPage(state.nextCursor)
        : api.conversationPage(query, state.nextCursor));
      if (token !== generation.current) return;
      putConversations(page.conversations);
      setState((s) => ({
        ...s,
        conversations: [
          ...new Map([...s.conversations, ...page.conversations].map((c) => [c.id, c])).values(),
        ],
        nextCursor: page.nextCursor,
        loading: false,
      }));
    } catch (e) {
      if (token === generation.current)
        setState((s) => ({ ...s, loading: false, error: errorMessage(e) }));
    }
  }
  if (state.query !== query)
    return (
      <p role="status" className="px-2.5 py-3 text-xs text-muted-foreground">
        Searching…
      </p>
    );
  return (
    <>
      {state.conversations.map((c) => (
        <SearchRow
          key={c.id}
          conversation={c}
          onChanged={(next) =>
            setState((s) => ({
              ...s,
              conversations: s.conversations.map((old) => (old.id === next.id ? next : old)),
            }))
          }
          onDeleted={(id) =>
            setState((s) => ({
              ...s,
              conversations: s.conversations.filter((old) => old.id !== id),
            }))
          }
          onRemoved={(id) =>
            setState((s) => ({ ...s, conversations: s.conversations.filter((c) => c.id !== id) }))
          }
        />
      ))}
      {state.loading && (
        <p role="status" className="px-2.5 py-3 text-xs text-muted-foreground">
          Searching…
        </p>
      )}
      {state.error && (
        <div className="space-y-2 p-2">
          <p role="alert" className="text-xs text-destructive">
            {state.error}
          </p>
          <Button size="sm" variant="outline" onClick={() => setRetry((n) => n + 1)}>
            Try again
          </Button>
        </div>
      )}
      {!state.loading && !state.error && state.conversations.length === 0 && (
        <p className="px-2.5 py-4 text-xs text-muted-foreground">No conversations found</p>
      )}
      {state.nextCursor && (
        <Button variant="outline" size="sm" disabled={state.loading} onClick={() => void more()}>
          {archived ? "More archived conversations" : "More search results"}
        </Button>
      )}
    </>
  );
}
