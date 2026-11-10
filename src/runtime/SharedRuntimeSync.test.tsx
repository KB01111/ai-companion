import { act, render, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { AssistantRuntime } from "@assistant-ui/react";
import type * as AssistantUi from "@assistant-ui/react";
import { conversation } from "../../tests/fixtures";
import type { SharedStateChanged, ActiveRunSnapshot } from "@/bindings";

const h = vi.hoisted(() => ({
  selected: "conv1",
  running: false,
  receive: undefined as ((event: { payload: SharedStateChanged }) => void) | undefined,
  loadThread: vi.fn(),
  importThread: vi.fn(),
  reload: vi.fn(),
  switchNew: vi.fn(),
  off: vi.fn(),
}));
vi.mock("@assistant-ui/react", async (importOriginal) => ({
  ...(await importOriginal<typeof AssistantUi>()),
  useAui: () => aui,
  useAuiState: (select: (state: unknown) => unknown) =>
    select({ threadListItem: { remoteId: h.selected } }),
}));
const aui = {
  threadListItem: () => ({ getState: () => ({ remoteId: h.selected }) }),
  threads: () => ({ switchToNewThread: h.switchNew }),
};
vi.mock("@/lib/tauri", () => ({
  hasNativeBackend: () => true,
  api: {
    loadBranchPage: h.loadThread,
    getSettings: async () => ({}),
    listProviders: async () => [],
  },
}));
vi.mock("@/bindings", () => ({
  events: {
    sharedStateChanged: () => ({
      listen: async (receive: typeof h.receive) => {
        h.receive = receive;
        return h.off;
      },
    }),
  },
}));
vi.mock("@/features/window-controls/window-role", () => ({ nativeEventWindow: () => ({}) }));
import { SharedRuntimeSync } from "./SharedRuntimeSync";
import { conversationRuns } from "./conversation-run";
import { getConversation } from "@/features/conversations/conversation-store";
import { acceptSharedState } from "./shared-state";

const runtime = {
  threads: { reload: h.reload },
  thread: { getState: () => ({ isRunning: h.running }), import: h.importThread },
} as unknown as AssistantRuntime;
const snapshot = (title: string) => ({
  conversation: conversation({ title }),
  messages: [],
  headId: null,
  nextCursor: null,
  branches: [],
});
beforeEach(() => {
  conversationRuns.set({});
  h.selected = "conv1";
  h.running = false;
  h.receive = undefined;
  h.loadThread.mockReset().mockResolvedValue(snapshot("original"));
  h.reload.mockReset().mockResolvedValue(undefined);
  h.importThread.mockReset();
  h.switchNew.mockReset().mockResolvedValue(undefined);
  h.off.mockReset();
});
it("purges cached temporary bodies and drafts in both mounted windows", async () => {
  const reset = vi.fn().mockResolvedValue(undefined),
    detach = vi.fn(),
    clear = vi.fn();
  const make = () =>
    ({
      ...runtime,
      threads: {
        ...runtime.threads,
        getState: () => ({ threadIds: ["cached"], archivedThreadIds: [], mainThreadId: "cached" }),
        getItemById: () => ({ getState: () => ({ remoteId: "temporary-both-windows" }), detach }),
        getById: () => ({ import: clear, composer: { reset } }),
      },
    }) as unknown as AssistantRuntime;
  render(
    <>
      <SharedRuntimeSync runtime={make()} />
      <SharedRuntimeSync runtime={make()} />
    </>,
  );
  await waitFor(() => expect(h.receive).toBeDefined());
  act(() =>
    acceptSharedState({ kind: "history", conversationId: "temporary-both-windows", deleted: true }),
  );
  await waitFor(() => expect(detach).toHaveBeenCalledTimes(2));
  expect(clear).toHaveBeenCalledTimes(2);
  expect(clear).toHaveBeenCalledWith({ messages: [] });
  expect(reset).toHaveBeenCalledTimes(2);
});
it("releases an observed terminal result after authoritative history import so message actions recover", async () => {
  const completed: ActiveRunSnapshot = {
    runId: "remote-run",
    conversationId: "conv1",
    ownerWindow: "companion",
    assistantMessageId: "answer",
    userMessageId: "question",
    provider: "openai",
    model: "m",
    lastSeq: 3,
    parts: [{ type: "text", text: "retained answer" }],
    approvals: [],
    context: null,
    runtime: null,
    usage: null,
    terminal: {
      type: "run.unsaved",
      message: "Answer not saved",
      parts: [{ type: "text", text: "retained answer" }],
    },
  };
  conversationRuns.set({ conv1: completed });
  render(<SharedRuntimeSync runtime={runtime} />);
  await waitFor(() => expect(h.importThread).toHaveBeenCalledTimes(1));
  expect(conversationRuns.get().conv1).toBeUndefined();

  conversationRuns.set({ conv1: completed });
  let finish!: (value: ReturnType<typeof snapshot>) => void;
  h.loadThread.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  act(() => h.receive!({ payload: { kind: "history", conversationId: "conv1", deleted: false } }));
  const newer = { ...completed, runId: "newer-run", terminal: null };
  act(() => conversationRuns.set({ conv1: newer }));
  await act(async () => finish(snapshot("latest")));
  expect(conversationRuns.get().conv1).toBe(newer);
});
it("refreshes an externally renamed selected conversation without replacing its runtime and ignores unrelated deletions", async () => {
  render(<SharedRuntimeSync runtime={runtime} />);
  await waitFor(() => expect(h.importThread).toHaveBeenCalledTimes(1));
  h.loadThread.mockResolvedValue(snapshot("external title"));
  act(() => h.receive!({ payload: { kind: "history", conversationId: "conv1", deleted: false } }));
  await waitFor(() => expect(getConversation("conv1")?.title).toBe("external title"));
  expect(h.importThread).toHaveBeenCalledTimes(2);
  act(() => h.receive!({ payload: { kind: "history", conversationId: "other", deleted: true } }));
  expect(h.switchNew).not.toHaveBeenCalled();
  act(() => h.receive!({ payload: { kind: "history", conversationId: "conv1", deleted: true } }));
  await waitFor(() => expect(h.switchNew).toHaveBeenCalledTimes(1));
});
it("does not import external history into an active owner or let an earlier load overwrite a later commit", async () => {
  h.running = true;
  render(<SharedRuntimeSync runtime={runtime} />);
  await waitFor(() => expect(h.loadThread).toHaveBeenCalledTimes(1));
  expect(h.importThread).not.toHaveBeenCalled();
  h.running = false;
  let finish!: (value: ReturnType<typeof snapshot>) => void;
  h.loadThread
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce(snapshot("latest"));
  act(() => h.receive!({ payload: { kind: "history", conversationId: "conv1", deleted: false } }));
  act(() => h.receive!({ payload: { kind: "history", conversationId: "conv1", deleted: false } }));
  await waitFor(() => expect(getConversation("conv1")?.title).toBe("latest"));
  await act(async () => finish(snapshot("stale")));
  expect(getConversation("conv1")?.title).toBe("latest");
  expect(h.importThread).toHaveBeenCalledTimes(1);
});
