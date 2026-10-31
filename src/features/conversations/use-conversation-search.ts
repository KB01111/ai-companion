import { useEffect, useState } from "react";

import { api } from "@/lib/tauri";

const EMPTY: ReadonlySet<string> = new Set();

/**
 * Ids of conversations whose *message text* matches the query. Title matches are handled by the
 * thread list itself; this adds the full-text part, searched in SQLite by the backend. Debounced
 * so typing does not query on every keystroke.
 */
export function useConversationSearchHits(query: string, delayMs = 200): ReadonlySet<string> {
  const trimmed = query.trim();
  const [result, setResult] = useState<{ query: string; ids: ReadonlySet<string> }>({
    query: "",
    ids: EMPTY,
  });

  useEffect(() => {
    if (trimmed.length < 2) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      api
        .listConversations(trimmed)
        .then((found) => {
          if (!cancelled) setResult({ query: trimmed, ids: new Set(found.map((c) => c.id)) });
        })
        .catch(() => {
          if (!cancelled) setResult({ query: trimmed, ids: EMPTY });
        });
    }, delayMs);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [trimmed, delayMs]);

  // Hits for an earlier query, or for a query too short to search, are not hits for this one.
  return trimmed.length >= 2 && result.query === trimmed ? result.ids : EMPTY;
}
