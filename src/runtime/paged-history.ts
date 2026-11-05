import type { BranchPage, ThreadSnapshot } from "@/bindings";
import { putConversation } from "@/features/conversations/conversation-store";
import { Store } from "@/lib/store";
import { api } from "@/lib/tauri";
import { closedTemporaryChats } from "./temporary-lifecycle";

export const historyPages = new Store<Record<string, BranchPage>>({});
const requests = new Map<string, number>();
const latestLoads = new Map<string, Promise<BranchPage>>();
const displayedParents = new Map<string, string | null>();
closedTemporaryChats.subscribe(() => {
  const closed = closedTemporaryChats.get();
  for (const id of closed) {
    requests.delete(id);
    latestLoads.delete(id);
    displayedParents.delete(id);
  }
  historyPages.update((all) =>
    Object.fromEntries(Object.entries(all).filter(([id]) => !closed.has(id))),
  );
});
export function rememberDisplayedBoundary(snapshot: ThreadSnapshot): void {
  displayedParents.set(snapshot.conversation.id, snapshot.messages[0]?.parentId ?? null);
}
function commit(id: string, page: BranchPage, token: number): BranchPage | Promise<BranchPage> {
  if (closedTemporaryChats.get().has(id)) throw new Error("Temporary chat has closed.");
  // A mount load and shared invalidation can overlap. Both callers must receive the newest
  // committed page; rejecting the mount load would leave assistant-ui in a false error state.
  if (requests.get(id) !== token) return latestLoads.get(id)!;
  putConversation(page.conversation);
  historyPages.set({ ...historyPages.get(), [id]: page });
  return page;
}
function begin(id: string) {
  const token = (requests.get(id) ?? 0) + 1;
  requests.set(id, token);
  return token;
}
function request(id: string, load: () => Promise<BranchPage>): Promise<BranchPage> {
  const token = begin(id);
  const pending = load().then((page) => commit(id, page, token));
  latestLoads.set(id, pending);
  return pending;
}
function prepend(page: BranchPage, earlier: BranchPage): BranchPage {
  return {
    ...page,
    messages: [...new Map([...earlier.messages, ...page.messages].map((m) => [m.id, m])).values()],
    nextCursor: earlier.nextCursor,
  };
}

/** All initial loads and external reconciliation share this bounded body-loading seam. */
export function loadPagedHistory(id: string, reset = false): Promise<BranchPage> {
  return request(id, async () => {
    const previous = historyPages.get()[id];
    let page = await api.loadBranchPage(id);
    const continuing =
      previous &&
      (previous.headId === page.headId || page.messages.some((m) => m.id === previous.headId));
    const count = !reset && continuing ? previous.messages.length : 0;
    while (page.nextCursor && page.messages.length < count) {
      const earlier = await api.loadBranchPage(id, page.headId, page.nextCursor);
      if (earlier.nextCursor === page.nextCursor) break;
      page = prepend(page, earlier);
    }
    return page;
  });
}

export async function earlierHistory(id: string): Promise<BranchPage> {
  // Rebase onto authoritative work already in flight before assigning pagination a generation.
  // A newer refresh can arrive while awaiting, so wait until the latest request is stable.
  let latest: Promise<BranchPage> | undefined;
  do {
    latest = latestLoads.get(id);
    if (latest) {
      try {
        await latest;
      } catch {
        // Retry the cached page only if newer authoritative work has not replaced this failure.
        if (latestLoads.get(id) === latest) break;
      }
    }
  } while (latest !== latestLoads.get(id));
  const page = historyPages.get()[id];
  if (!page?.nextCursor) throw new Error("There are no earlier messages to load.");
  return request(id, async () =>
    prepend(page, await api.loadBranchPage(id, page.headId, page.nextCursor)),
  );
}

/** An edited first visible user has a new ID; its real parent still belongs to the prior page. */
export function canonicalParent(id: string, displayedParent: string | null): string | null {
  if (displayedParent) return displayedParent;
  return displayedParents.has(id)
    ? displayedParents.get(id)!
    : (historyPages.get()[id]?.messages[0]?.parentId ?? null);
}
