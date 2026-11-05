import type { ConversationSummary } from "@/bindings";
import { Store, useStoreSelector } from "@/lib/store";
import { closedTemporaryChats } from "@/runtime/temporary-lifecycle";

/**
 * Conversation metadata (model, workspace, title) keyed by conversation id. assistant-ui owns the
 * message tree and the thread list; this holds the extra per-conversation facts the UI needs.
 */
export const conversationStore = new Store<Readonly<Record<string, ConversationSummary>>>({});
closedTemporaryChats.subscribe(() =>
  conversationStore.update((all) =>
    Object.fromEntries(Object.entries(all).filter(([id]) => !closedTemporaryChats.get().has(id))),
  ),
);

export function putConversation(conversation: ConversationSummary): void {
  if (closedTemporaryChats.get().has(conversation.id)) return;
  conversationStore.update((all) => ({ ...all, [conversation.id]: conversation }));
}

export function putConversations(list: readonly ConversationSummary[]): void {
  conversationStore.update((all) => {
    const next = { ...all };
    for (const c of list) if (!closedTemporaryChats.get().has(c.id)) next[c.id] = c;
    return next;
  });
}

export function removeConversation(id: string): void {
  conversationStore.update((all) => {
    const { [id]: _removed, ...rest } = all;
    return rest;
  });
}

export function getConversation(id: string | undefined): ConversationSummary | undefined {
  return id ? conversationStore.get()[id] : undefined;
}

export function useConversation(id: string | undefined): ConversationSummary | undefined {
  return useStoreSelector(conversationStore, (all) => (id ? all[id] : undefined));
}
