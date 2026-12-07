import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ActiveRunSnapshot, AgentObservation } from "@/bindings";

const h = vi.hoisted(() => ({
  native: true,
  role: "main",
  listeners: new Set<(event: { payload: AgentObservation }) => void>(),
  activeRunSnapshot: vi.fn(),
  cancelRun: vi.fn(),
}));

vi.mock("@/bindings", () => ({
  events: {
    agentObservation: () => ({
      listen: async (cb: (event: { payload: AgentObservation }) => void) => {
        h.listeners.add(cb);
        return () => {
          h.listeners.delete(cb);
        };
      },
    }),
  },
}));

vi.mock("@/lib/tauri", () => ({
  hasNativeBackend: () => h.native,
  api: {
    activeRunSnapshot: (id: string) => h.activeRunSnapshot(id),
    cancelRun: (runId: string) => h.cancelRun(runId),
  },
}));

vi.mock("@/features/window-controls/window-role", () => ({
  windowRole: () => h.role,
  nativeEventWindow: () => ({ label: h.role }),
}));

import { visibilityStore } from "@/features/window-controls/window-state";
import { toolLiveStore } from "./approvals-store";
import { contextNotices, runtimeProgress } from "./context-notices";
import {
  conversationRuns,
  localRunIds,
  releaseReconciledRun,
  useConversationRun,
} from "./conversation-run";
import { closedTemporaryChats } from "./temporary-lifecycle";

function makeSnapshot(overrides: Partial<ActiveRunSnapshot> = {}): ActiveRunSnapshot {
  return {
    runId: "run-1",
    conversationId: "conv-1",
    assistantMessageId: "msg-1",
    userMessageId: "user-1",
    ownerWindow: "main",
    provider: "openai",
    model: "gpt-5",
    lastSeq: 1,
    parts: [],
    approvals: [],
    context: null,
    runtime: null,
    usage: null,
    terminal: null,
    ...overrides,
  };
}

beforeEach(() => {
  h.native = true;
  h.role = "main";
  h.listeners.clear();
  h.activeRunSnapshot.mockReset().mockResolvedValue(null);
  h.cancelRun.mockReset().mockResolvedValue(undefined);
  conversationRuns.set({});
  localRunIds.set(new Set());
  toolLiveStore.set({});
  contextNotices.set({});
  runtimeProgress.set({});
  closedTemporaryChats.set(new Set());
  visibilityStore.set(true);
});

describe("useConversationRun and conversation-run store", () => {
  it("reports idle state and no-op stop when no native backend is present", async () => {
    h.native = false;
    const { result } = renderHook(() => useConversationRun("conv-1"));
    expect(result.current.snapshot).toBeUndefined();
    expect(result.current.isBusy).toBe(false);
    expect(result.current.isRemoteOwner).toBe(false);
    await result.current.stop();
    expect(h.cancelRun).not.toHaveBeenCalled();
  });

  it("observes active runs, distinguishes local vs remote ownership, and cancels the run", async () => {
    const remoteRun = makeSnapshot({ ownerWindow: "companion", runId: "run-remote" });
    h.activeRunSnapshot.mockResolvedValue(remoteRun);

    const { result, unmount } = renderHook(() => useConversationRun("conv-1"));
    await waitFor(() => expect(result.current.snapshot?.runId).toBe("run-remote"));
    expect(result.current.isBusy).toBe(true);
    expect(result.current.isRemoteOwner).toBe(true);

    await result.current.stop();
    expect(h.cancelRun).toHaveBeenCalledWith("run-remote");

    // Mark as owned by this window and locally started -> no longer remote owner.
    act(() => {
      localRunIds.set(new Set(["run-remote"]));
      conversationRuns.set({
        "conv-1": makeSnapshot({ ownerWindow: "main", runId: "run-remote" }),
      });
    });
    expect(result.current.isRemoteOwner).toBe(false);

    unmount();
  });

  it("releases reconciled terminal runs only when runId matches and run is terminal", () => {
    const active = makeSnapshot({ runId: "run-a", terminal: null });
    const finished = makeSnapshot({
      runId: "run-b",
      terminal: { type: "run.completed", finishReason: "stop", title: null, parts: [] },
    });
    conversationRuns.set({ "conv-a": active, "conv-b": finished });

    // Non-terminal run must not be released.
    releaseReconciledRun("conv-a", "run-a");
    expect(conversationRuns.get()["conv-a"]).toBeDefined();

    // Mismatched runId must not release.
    releaseReconciledRun("conv-b", "wrong-run");
    expect(conversationRuns.get()["conv-b"]).toBeDefined();

    // Matching terminal run releases cleanly.
    releaseReconciledRun("conv-b", "run-b");
    expect(conversationRuns.get()["conv-b"]).toBeUndefined();
  });

  it("cleans up run state when a temporary chat is closed", async () => {
    const tempRun = makeSnapshot({
      conversationId: "temporary-1",
      runId: "run-temp",
      parts: [
        {
          type: "tool-call",
          toolCallId: "tc-1",
          toolName: "read",
          args: {},
          argsText: "{}",
        },
      ],
    });
    h.activeRunSnapshot.mockResolvedValue(tempRun);
    localRunIds.set(new Set(["run-temp"]));

    const { unmount } = renderHook(() => useConversationRun("temporary-1"));
    await waitFor(() => expect(conversationRuns.get()["temporary-1"]?.runId).toBe("run-temp"));

    act(() => {
      closedTemporaryChats.set(new Set(["temporary-1"]));
    });
    expect(conversationRuns.get()["temporary-1"]).toBeUndefined();
    expect(localRunIds.get().has("run-temp")).toBe(false);
    unmount();
  });
});
