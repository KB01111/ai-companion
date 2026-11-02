import { beforeEach, describe, expect, it, vi } from "vitest";

import type { StoredMessage, ThreadSnapshot } from "@/bindings";

import { conversation } from "../../tests/fixtures";

const { api } = vi.hoisted(() => ({
  api: {
    listConversations: vi.fn(),
    conversationPage: vi.fn(),
    getConversation: vi.fn(),
    createConversation: vi.fn(),
    renameConversation: vi.fn(),
    deleteConversation: vi.fn(),
    loadBranchPage: vi.fn(),
    setConversationArchived: vi.fn(),
  },
}));
vi.mock("@/lib/tauri", () => ({ api }));

import { conversationStore, getConversation } from "@/features/conversations/conversation-store";

import {
  createHistoryAdapter,
  resolveConversationId,
  threadListAdapter,
  toRepository,
} from "./thread-adapters";

function message(over: Partial<StoredMessage>): StoredMessage {
  return {
    id: "m",
    conversationId: "conv1",
    parentId: null,
    role: "user",
    parts: [{ type: "text", text: "hi" }],
    status: "complete",
    stopReason: null,
    provider: null,
    model: null,
    usage: null,
    error: null,
    createdAt: 1_700_000_000_000,
    ...over,
  };
}

function snapshot(messages: StoredMessage[], headId: string | null): ThreadSnapshot {
  return { conversation: conversation(), messages, headId };
}

beforeEach(() => {
  conversationStore.set({});
  Object.values(api).forEach((f) => f.mockReset());
});

it("passes the keyset cursor and merges older pages without dropping known chats", async () => {
  api.conversationPage
    .mockResolvedValueOnce({ conversations: [conversation({ id: "new" })], nextCursor: "cursor" })
    .mockResolvedValueOnce({ conversations: [conversation({ id: "old" })], nextCursor: null });
  const first = await threadListAdapter.list();
  const second = await threadListAdapter.list({ after: first.nextCursor });
  expect(api.conversationPage).toHaveBeenLastCalledWith(null, "cursor");
  expect(second.threads[0]?.remoteId).toBe("old");
  expect(Object.keys(conversationStore.get()).sort()).toEqual(["new", "old"]);
});

describe("toRepository", () => {
  const items = (s: ThreadSnapshot) => toRepository(s).messages.map((m) => m.message);

  it("restores all incomplete stop reasons, including older complete rows", () => {
    for (const status of ["complete", "incomplete"] as const) {
      for (const [stopReason, reason] of [
        ["length", "length"],
        ["max_steps", "other"],
        ["content_filter", "content-filter"],
        ["cancelled", "cancelled"],
        ["interrupted", "other"],
      ]) {
        const [assistant] = items(
          snapshot([message({ role: "assistant", status, stopReason })], "m"),
        );
        expect(assistant?.status).toMatchObject({ type: "incomplete", reason });
      }
    }
  });

  it("restores a conversation with its message roles and text", () => {
    const repo = items(
      snapshot(
        [
          message({ id: "u1", role: "user", parts: [{ type: "text", text: "question" }] }),
          message({
            id: "a1",
            role: "assistant",
            parentId: "u1",
            parts: [{ type: "text", text: "answer" }],
            provider: "openai",
            model: "m1",
          }),
        ],
        "a1",
      ),
    );
    expect(repo.map((m) => m.role)).toEqual(["user", "assistant"]);
    expect(repo[1]).toMatchObject({
      content: [{ type: "text", text: "answer" }],
      metadata: { custom: { provider: "openai", model: "m1" } },
    });
  });

  it("keeps only text in user messages", () => {
    const [user] = items(
      snapshot(
        [
          message({
            id: "u1",
            parts: [
              { type: "text", text: "hi" },
              { type: "tool-call", toolCallId: "x", toolName: "t", args: {}, argsText: "{}" },
            ],
          }),
        ],
        "u1",
      ),
    );
    expect(user?.content).toEqual([{ type: "text", text: "hi" }]);
  });

  it("restores tool calls with their results on assistant messages", () => {
    const [, assistant] = items(
      snapshot(
        [
          message({ id: "u1" }),
          message({
            id: "a1",
            role: "assistant",
            parentId: "u1",
            parts: [
              {
                type: "tool-call",
                toolCallId: "c1",
                toolName: "read_text_file",
                args: { path: "a" },
                argsText: '{"path":"a"}',
                result: { bytes: 1 },
              },
            ],
          }),
        ],
        "a1",
      ),
    );
    expect(assistant?.content).toEqual([
      {
        type: "tool-call",
        toolCallId: "c1",
        toolName: "read_text_file",
        args: { path: "a" },
        argsText: '{"path":"a"}',
        result: { bytes: 1 },
      },
    ]);
  });

  it.each([
    ["complete", null, { type: "complete", reason: "stop" }],
    ["error", null, { type: "incomplete", reason: "error", error: "The run failed." }],
    ["incomplete", "length", { type: "incomplete", reason: "length" }],
    ["incomplete", "cancelled", { type: "incomplete", reason: "cancelled" }],
    ["incomplete", "interrupted", { type: "incomplete", reason: "other" }],
    ["running", null, { type: "incomplete", reason: "other" }],
  ] as const)(
    "shows a stored %s message (stop reason %s) as %j",
    (status, stopReason, expected) => {
      const [, assistant] = items(
        snapshot(
          [
            message({ id: "u1" }),
            message({ id: "a1", role: "assistant", parentId: "u1", status, stopReason }),
          ],
          "a1",
        ),
      );
      expect(assistant).toMatchObject({ status: expected });
    },
  );

  it("surfaces the stored error text", () => {
    const [, assistant] = items(
      snapshot(
        [
          message({ id: "u1" }),
          message({
            id: "a1",
            role: "assistant",
            parentId: "u1",
            status: "error",
            error: "Rate limit reached",
          }),
        ],
        "a1",
      ),
    );
    expect(assistant).toMatchObject({
      status: { type: "incomplete", reason: "error", error: "Rate limit reached" },
    });
  });

  it("keeps regenerated answers as branches and opens the one the backend says is current", () => {
    const repo = toRepository(
      snapshot(
        [
          message({ id: "u1" }),
          message({
            id: "a1",
            role: "assistant",
            parentId: "u1",
            parts: [{ type: "text", text: "first" }],
          }),
          message({
            id: "a2",
            role: "assistant",
            parentId: "u1",
            parts: [{ type: "text", text: "second" }],
          }),
        ],
        "a2",
      ),
    );
    expect(repo.messages).toHaveLength(3);
    expect(repo.headId).toBe("a2");
  });
});

describe("history adapter", () => {
  it("loads the stored thread and remembers its conversation metadata", async () => {
    api.loadBranchPage.mockResolvedValue({
      ...snapshot([message({ id: "u1" })], "u1"),
      nextCursor: null,
      branches: [],
    });
    const result = await createHistoryAdapter(() => "conv1").load();
    expect(api.loadBranchPage).toHaveBeenCalledWith("conv1");
    expect(result.messages).toHaveLength(1);
    expect(getConversation("conv1")?.model).toBe("gpt-test");
  });

  it("loads nothing for a thread that has no conversation yet", async () => {
    expect(await createHistoryAdapter(() => undefined).load()).toEqual({ messages: [] });
    expect(api.loadBranchPage).not.toHaveBeenCalled();
  });

  it("never writes: the backend is the only writer of messages", async () => {
    await createHistoryAdapter(() => "conv1").append({
      parentId: null,
      message: message({}) as never,
    });
    expect(Object.values(api).every((f) => f.mock.calls.length === 0)).toBe(true);
  });
});

describe("thread list adapter", () => {
  it("lists conversations and caches their metadata", async () => {
    api.conversationPage.mockResolvedValue({
      conversations: [conversation({ id: "a", title: "A" }), conversation({ id: "b", title: "B" })],
      nextCursor: null,
    });
    const { threads } = await threadListAdapter.list();
    expect(threads).toEqual([
      { status: "regular", remoteId: "a", title: "A", lastMessageAt: new Date(1_700_000_000_000) },
      { status: "regular", remoteId: "b", title: "B", lastMessageAt: new Date(1_700_000_000_000) },
    ]);
    expect(getConversation("b")?.title).toBe("B");
  });

  it("creates a conversation on first send and maps the local id to it", async () => {
    api.createConversation.mockResolvedValue(conversation({ id: "server-id" }));
    const out = await threadListAdapter.initialize("local-thread-1");
    expect(out).toEqual({ remoteId: "server-id" });
    expect(api.createConversation).toHaveBeenCalledWith(null, null);
    expect(resolveConversationId("local-thread-1")).toBe("server-id");
    expect(resolveConversationId("already-remote")).toBe("already-remote");
    expect(resolveConversationId(undefined)).toBeUndefined();
  });

  it("renames and deletes through the backend, keeping the cache in step", async () => {
    conversationStore.set({ c1: conversation({ id: "c1", title: "Old" }) });
    await threadListAdapter.rename("c1", "New title");
    expect(api.renameConversation).toHaveBeenCalledWith("c1", "New title");
    expect(getConversation("c1")?.title).toBe("New title");

    await threadListAdapter.delete("c1");
    expect(api.deleteConversation).toHaveBeenCalledWith("c1");
    expect(getConversation("c1")).toBeUndefined();
  });

  it("archives and restores through the backend", async () => {
    conversationStore.set({ c1: conversation({ id: "c1" }) });
    await threadListAdapter.archive("c1");
    expect(api.setConversationArchived).toHaveBeenLastCalledWith("c1", true);
    expect(getConversation("c1")?.archived).toBe(true);
    await threadListAdapter.unarchive!("c1");
    expect(api.setConversationArchived).toHaveBeenLastCalledWith("c1", false);
    expect(getConversation("c1")?.archived).toBe(false);
  });

  it("fetches a single thread's header", async () => {
    api.getConversation.mockResolvedValue(conversation());
    await expect(threadListAdapter.fetch("conv1")).resolves.toEqual({
      status: "regular",
      remoteId: "conv1",
      title: "New chat",
      lastMessageAt: new Date(1_700_000_000_000),
    });
  });
});
