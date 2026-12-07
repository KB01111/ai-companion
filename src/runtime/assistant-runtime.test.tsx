import { act, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ReactNode } from "react";

import type { UnsavedRun } from "@/bindings";

const h = vi.hoisted(() => ({
  importFn: vi.fn(),
  isRunning: false,
  loadPagedHistory: vi.fn(),
  toRepository: vi.fn((snap: unknown) => ({ converted: snap })),
  onResolved: undefined as ((answer: UnsavedRun) => Promise<void>) | undefined,
  remoteThreadArgs: undefined as Record<string, unknown> | undefined,
}));

vi.mock("@assistant-ui/react", () => ({
  AssistantRuntimeProvider: ({ children }: { children: ReactNode }) => (
    <div data-testid="provider">{children}</div>
  ),
  useAui: () => ({
    threadListItem: () => ({
      getState: () => ({ remoteId: "conv-1" }),
      initialize: vi.fn().mockResolvedValue({ remoteId: "conv-init" }),
    }),
  }),
  useLocalRuntime: vi.fn(() => ({ local: true })),
  useRemoteThreadListRuntime: (args: Record<string, unknown>) => {
    h.remoteThreadArgs = args;
    return {
      thread: {
        getState: () => ({ isRunning: h.isRunning }),
        import: h.importFn,
      },
    };
  },
}));

vi.mock("./paged-history", () => ({
  loadPagedHistory: (id: string) => h.loadPagedHistory(id),
}));
vi.mock("./asset-attachments", () => ({
  createAssetAdapter: vi.fn(() => ({ attachments: true })),
}));
vi.mock("./tauri-adapter", () => ({
  tauriChatModel: { run: vi.fn() },
}));
vi.mock("./thread-adapters", () => ({
  createHistoryAdapter: vi.fn(() => ({ history: true })),
  resolveConversationId: (id: string | undefined) => id,
  threadListAdapter: { list: vi.fn() },
  toRepository: (snap: unknown) => h.toRepository(snap),
}));
vi.mock("./SharedRuntimeSync", () => ({
  SharedRuntimeSync: () => <div data-testid="shared-sync" />,
}));
vi.mock("./UnsavedAnswers", () => ({
  UnsavedAnswers: ({ onResolved }: { onResolved?: (answer: UnsavedRun) => Promise<void> }) => {
    h.onResolved = onResolved;
    return <div data-testid="unsaved-answers" />;
  },
}));

import { AssistantRuntime } from "./assistant-runtime";

beforeEach(() => {
  h.importFn.mockReset();
  h.isRunning = false;
  h.loadPagedHistory.mockReset().mockResolvedValue({ messages: [{ id: "m1" }] });
  h.toRepository.mockClear();
  h.onResolved = undefined;
  h.remoteThreadArgs = undefined;
});

function unsaved(conversationId: string): UnsavedRun {
  return {
    runId: "run-1",
    message: {
      id: "m1",
      conversationId,
      parentId: null,
      role: "assistant",
      parts: [{ type: "text", text: "saved" }],
      status: "complete",
      stopReason: "stop",
      provider: "openai",
      model: "gpt-5",
      usage: null,
      error: null,
      createdAt: 1,
    },
    error: "disk full",
  };
}

describe("AssistantRuntime", () => {
  it("mounts provider, shared sync, children, and unsaved answer recovery", () => {
    const onThreadIdChange = vi.fn();
    render(
      <AssistantRuntime threadId="conv-1" onThreadIdChange={onThreadIdChange}>
        <span>workspace</span>
      </AssistantRuntime>,
    );
    expect(screen.getByTestId("provider")).toBeInTheDocument();
    expect(screen.getByTestId("shared-sync")).toBeInTheDocument();
    expect(screen.getByTestId("unsaved-answers")).toBeInTheDocument();
    expect(screen.getByText("workspace")).toBeInTheDocument();
    expect(h.remoteThreadArgs?.threadId).toBe("conv-1");
    expect(h.remoteThreadArgs?.onThreadIdChange).toBe(onThreadIdChange);
  });

  it("reloads and imports history when an unsaved answer for the active thread resolves", async () => {
    render(
      <AssistantRuntime threadId="conv-1" onThreadIdChange={vi.fn()}>
        <span />
      </AssistantRuntime>,
    );
    await act(async () => {
      await h.onResolved?.(unsaved("conv-1"));
    });
    expect(h.loadPagedHistory).toHaveBeenCalledWith("conv-1");
    expect(h.importFn).toHaveBeenCalledWith({ converted: { messages: [{ id: "m1" }] } });
  });

  it("ignores resolved unsaved answers for other conversations or while running", async () => {
    render(
      <AssistantRuntime threadId="conv-1" onThreadIdChange={vi.fn()}>
        <span />
      </AssistantRuntime>,
    );
    await act(async () => {
      await h.onResolved?.(unsaved("conv-other"));
    });
    expect(h.loadPagedHistory).not.toHaveBeenCalled();

    h.isRunning = true;
    await act(async () => {
      await h.onResolved?.(unsaved("conv-1"));
    });
    expect(h.loadPagedHistory).toHaveBeenCalledWith("conv-1");
    expect(h.importFn).not.toHaveBeenCalled();
  });
});
