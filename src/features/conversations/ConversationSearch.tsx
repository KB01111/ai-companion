import { useEffect, useRef, useState } from "react";
import { useAui } from "@assistant-ui/react";
import type { ConversationPage } from "@/bindings";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import { putConversations } from "./conversation-store";
import { useStore } from "@/lib/store";
import { historyRevision } from "@/runtime/shared-state";

/** Search has its own cursor: results can open an ID that the history list has never loaded. */
export function ConversationSearch({ query }: { query: string }) {
  const revision = useStore(historyRevision);
  const aui = useAui();
  const generation = useRef(0);
  const [state, setState] = useState<
    ConversationPage & { query: string; loading: boolean; error: string }
  >({ query: "", conversations: [], nextCursor: null, loading: false, error: "" });
  useEffect(() => {
    const token = ++generation.current;
    const timer = window.setTimeout(() => {
      setState({ query, conversations: [], nextCursor: null, loading: true, error: "" });
      api
        .conversationPage(query)
        .then((page) => {
          if (generation.current !== token) return;
          putConversations(page.conversations);
          setState({ ...page, query, loading: false, error: "" });
        })
        .catch((error) => {
          if (generation.current === token)
            setState({
              query,
              conversations: [],
              nextCursor: null,
              loading: false,
              error: errorMessage(error),
            });
        });
    }, 200);
    return () => {
      generation.current = token + 1;
      window.clearTimeout(timer);
    };
  }, [query, revision]);
  async function more() {
    const token = generation.current;
    setState((s) => ({ ...s, loading: true, error: "" }));
    try {
      const page = await api.conversationPage(query, state.nextCursor);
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
    } catch (error) {
      if (token === generation.current)
        setState((s) => ({ ...s, loading: false, error: errorMessage(error) }));
    }
  }
  if (state.query !== query) return <p role="status">Searching…</p>;
  return (
    <>
      {state.conversations.map((c) => (
        <Button
          key={c.id}
          variant="ghost"
          className="justify-start truncate"
          data-slot="aui_thread-list-item-trigger"
          onClick={() => aui.threads().switchToThread(c.id)}
        >
          {c.title}
        </Button>
      ))}
      {state.loading && <p role="status">Searching…</p>}
      {state.error && <p role="alert">{state.error}</p>}
      {!state.loading && !state.error && state.conversations.length === 0 && (
        <p>No threads found</p>
      )}
      {state.nextCursor && (
        <Button variant="outline" disabled={state.loading} onClick={() => void more()}>
          More search results
        </Button>
      )}
    </>
  );
}
