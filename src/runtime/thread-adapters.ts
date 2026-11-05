/**
 * assistant-ui's persistence seams, backed by the Rust database.
 *
 * * `threadListAdapter` maps the thread list to conversations (create, rename, delete, titles).
 * * `createHistoryAdapter` loads a conversation's message tree. It never writes: the backend
 *   persists user and assistant messages itself while the run executes, so a hidden window or an
 *   interrupted run still leaves a complete record, and there is exactly one writer.
 */
import {
  ExportedMessageRepository,
  type ExportedMessageRepositoryItem,
  type RemoteThreadListAdapter,
  type ThreadHistoryAdapter,
} from "@assistant-ui/react";
import { createAssistantStream } from "assistant-stream";

import type { MessageStatus, StoredMessage, ThreadSnapshot } from "@/bindings";
import {
  getConversation,
  putConversation,
  putConversations,
  removeConversation,
} from "@/features/conversations/conversation-store";
import { api } from "@/lib/tauri";

import { fromBackendParts } from "./run-content";
import { storedAttachments } from "./asset-attachments";
import { loadPagedHistory, rememberDisplayedBoundary } from "./paged-history";
import { closedTemporaryChats } from "./temporary-lifecycle";

/** assistant-ui hands out a local id until a thread is initialised; map it to the conversation. */
const localToRemote = new Map<string, string>();
closedTemporaryChats.subscribe(() => {
  for (const [local, remote] of localToRemote)
    if (closedTemporaryChats.get().has(remote)) localToRemote.delete(local);
});

export function resolveConversationId(threadId: string | undefined): string | undefined {
  return threadId === undefined ? undefined : (localToRemote.get(threadId) ?? threadId);
}

type LikeStatus = NonNullable<
  Parameters<typeof ExportedMessageRepository.fromBranchableArray>[0][number]["message"]["status"]
>;

export function statusOf(
  message: Pick<StoredMessage, "status" | "stopReason" | "error">,
): LikeStatus {
  const status: MessageStatus = message.status;
  if (status === "complete" || status === "incomplete") {
    switch (message.stopReason) {
      case "length":
        return { type: "incomplete", reason: "length" };
      case "content_filter":
        return { type: "incomplete", reason: "content-filter" };
      case "cancelled":
        return { type: "incomplete", reason: "cancelled" };
      case "max_steps":
      case "interrupted":
        return { type: "incomplete", reason: "other" };
    }
  }
  switch (status) {
    case "complete":
      return { type: "complete", reason: "stop" };
    case "error":
      return { type: "incomplete", reason: "error", error: message.error ?? "The run failed." };
    case "incomplete":
      return message.stopReason === "length"
        ? { type: "incomplete", reason: "length" }
        : {
            type: "incomplete",
            reason: message.stopReason === "cancelled" ? "cancelled" : "other",
          };
    case "running":
      // A run that was still going when the app stopped; it cannot be resumed.
      return { type: "incomplete", reason: "other" };
  }
}

export function toRepository(snapshot: ThreadSnapshot): ExportedMessageRepository {
  rememberDisplayedBoundary(snapshot);
  const included = new Set(snapshot.messages.map((m) => m.id));
  const items = snapshot.messages.map((m) => ({
    parentId: m.parentId && included.has(m.parentId) ? m.parentId : null,
    message:
      m.role === "user"
        ? ({
            id: m.id,
            role: "user",
            createdAt: new Date(m.createdAt),
            content: fromBackendParts(m.parts.filter((p) => p.type !== "asset")).filter(
              (p) => p.type !== "tool-call",
            ),
            attachments: storedAttachments(m.parts),
          } as const)
        : ({
            id: m.id,
            role: "assistant",
            createdAt: new Date(m.createdAt),
            content: fromBackendParts(m.parts),
            status: statusOf(m),
            metadata: { custom: { provider: m.provider, model: m.model, usage: m.usage } },
          } as const),
  }));
  return ExportedMessageRepository.fromBranchableArray(items, { headId: snapshot.headId });
}

export function createHistoryAdapter(getRemoteId: () => string | undefined): ThreadHistoryAdapter {
  return {
    async load() {
      const id = getRemoteId();
      if (!id) return { messages: [] };
      const snapshot = await loadPagedHistory(id);
      putConversation(snapshot.conversation);
      return toRepository(snapshot);
    },
    // Persisted by the backend while the run executes; intentionally a no-op.
    append(_item: ExportedMessageRepositoryItem) {
      return Promise.resolve();
    },
  };
}

let loadedThreadCount = 0;
export const threadListAdapter: RemoteThreadListAdapter = {
  async list(params) {
    const page = await api.conversationPage(null, params?.after ?? null);
    const conversations = [...page.conversations];
    let nextCursor = page.nextCursor;
    // A shared invalidation refreshes every already-loaded page without collapsing history.
    if (!params?.after) {
      while (nextCursor && conversations.length < loadedThreadCount) {
        const next = await api.conversationPage(null, nextCursor);
        conversations.push(...next.conversations);
        if (next.nextCursor === nextCursor) break;
        nextCursor = next.nextCursor;
      }
      loadedThreadCount = conversations.length;
    } else loadedThreadCount += conversations.length;
    putConversations(conversations);
    return {
      nextCursor: nextCursor ?? undefined,
      threads: conversations.map((c) => ({
        status: "regular" as const,
        remoteId: c.id,
        title: c.title,
        lastMessageAt: new Date(c.lastMessageAt ?? c.createdAt),
      })),
    };
  },

  async initialize(threadId) {
    // The backend applies the user's current default provider and model.
    const conversation = await api.createConversation(null, null);
    putConversation(conversation);
    localToRemote.set(threadId, conversation.id);
    return { remoteId: conversation.id };
  },

  async rename(remoteId, title) {
    await api.renameConversation(remoteId, title);
    const known = getConversation(remoteId);
    if (known) putConversation({ ...known, title });
  },

  async archive(remoteId) {
    await api.setConversationArchived(remoteId, true);
    const known = getConversation(remoteId);
    if (known) putConversation({ ...known, archived: true });
  },
  async unarchive(remoteId) {
    await api.setConversationArchived(remoteId, false);
    const known = getConversation(remoteId);
    if (known) putConversation({ ...known, archived: false });
  },

  async delete(remoteId) {
    await api.deleteConversation(remoteId);
    removeConversation(remoteId);
  },

  async fetch(threadId) {
    if (closedTemporaryChats.get().has(threadId)) throw new Error("Temporary chat has closed.");
    const conversation = await api.getConversation(threadId);
    putConversation(conversation);
    return {
      status: conversation.archived ? ("archived" as const) : ("regular" as const),
      remoteId: conversation.id,
      title: conversation.title,
      lastMessageAt: new Date(conversation.lastMessageAt ?? conversation.createdAt),
    };
  },

  // Titles are derived by the backend when the first run ends; this just reports that title.
  generateTitle(remoteId) {
    return Promise.resolve(
      createAssistantStream(async (controller) => {
        const known = getConversation(remoteId) ?? (await api.getConversation(remoteId));
        controller.appendText(known.title);
      }),
    );
  },
};
