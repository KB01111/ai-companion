import { act, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { CapabilityJob } from "@/bindings";
const state = vi.hoisted(() => ({
  listeners: [] as ((e: { payload: { job: CapabilityJob } }) => void)[],
  list: vi.fn(),
  cancel: vi.fn(),
  resolve: vi.fn(),
}));
vi.mock("@/bindings", () => ({
  events: {
    capabilityJobChanged: () => ({
      listen: vi.fn(async (cb: (e: { payload: { job: CapabilityJob } }) => void) => {
        state.listeners.push(cb);
        return () => {
          state.listeners = state.listeners.filter((v) => v !== cb);
        };
      }),
    }),
  },
}));
vi.mock("@/features/window-controls/window-role", () => ({ nativeEventWindow: () => ({}) }));
vi.mock("@/lib/tauri", () => ({
  api: {
    listCapabilityJobs: (...a: unknown[]) => state.list(...a),
    cancelCapabilityJob: (...a: unknown[]) => state.cancel(...a),
    resolveCapabilitySave: (...a: unknown[]) => state.resolve(...a),
  },
  errorMessage: (e: unknown) => String(e),
}));
import { useCapabilityJobs } from "./capability-jobs";
import { CapabilityJobs } from "./CapabilityJobs";
import { forgetTemporaryChat } from "./temporary-lifecycle";
const running: CapabilityJob = {
  id: "job",
  conversationId: "c",
  capability: "vision",
  status: "running",
  progress: 10,
  result: null,
  error: null,
  updatedAt: 1,
};
beforeEach(() => {
  state.listeners = [];
  state.list.mockReset();
  state.cancel.mockReset().mockResolvedValue(undefined);
  state.resolve.mockReset().mockResolvedValue(undefined);
});
it("purges temporary results in both windows and ignores late terminal events", async () => {
  const job = {
    ...running,
    conversationId: "temporary-job-close",
    result: {
      type: "content" as const,
      parts: [{ type: "text" as const, text: "private result" }],
    },
  };
  state.list.mockResolvedValue([job]);
  const main = renderHook(useCapabilityJobs),
    companion = renderHook(useCapabilityJobs);
  await waitFor(() => expect(companion.result.current.jobs).toHaveLength(1));
  act(() => forgetTemporaryChat(job.conversationId));
  act(() => state.listeners.forEach((receive) => receive({ payload: { job } })));
  expect(main.result.current.jobs).toHaveLength(0);
  expect(companion.result.current.jobs).toHaveLength(0);
});
it("keeps failed research guidance visible without offering a save retry", async () => {
  state.list.mockResolvedValue([
    {
      ...running,
      id: "failure",
      capability: "web-research",
      status: "failed",
      error: "Service HTTP 429. Retry research later.",
    },
  ]);
  render(<CapabilityJobs />);
  expect(await screen.findByText(/Service HTTP 429/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Retry save" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Dismiss operation" }));
  expect(screen.queryByText(/Service HTTP 429/)).toBeNull();
});
it("purges labelled audio transcripts from both windows and rejects late delivery", async () => {
  const job: CapabilityJob = {
    ...running,
    conversationId: "temporary-transcript-close",
    capability: "audio-transcription",
    status: "completed",
    result: { type: "transcription", assetId: "audio", text: "Private imported transcript" },
  };
  state.list.mockResolvedValue([job]);
  const main = renderHook(useCapabilityJobs),
    companion = renderHook(useCapabilityJobs);
  await waitFor(() => expect(main.result.current.jobs).toHaveLength(1));
  await waitFor(() => expect(companion.result.current.jobs).toHaveLength(1));
  act(() => forgetTemporaryChat(job.conversationId!));
  act(() => state.listeners.forEach((receive) => receive({ payload: { job } })));
  expect(main.result.current.jobs).toHaveLength(0);
  expect(companion.result.current.jobs).toHaveLength(0);
});

const retained: CapabilityJob = {
  ...running,
  id: "retained",
  status: "completed",
  progress: 100,
  result: { type: "content", parts: [{ type: "text", text: "Keep this unsaved answer" }] },
  error: "Result not saved. Retry saving or explicitly discard it before closing.",
};
const completedHistory = Array.from({ length: 205 }, (_, index): CapabilityJob => ({
  ...running,
  id: `completed-${index}`,
  status: "completed",
  progress: 100,
  updatedAt: index + 2,
}));
function publishCompletedHistory() {
  completedHistory.forEach((job) => state.listeners.forEach((fn) => fn({ payload: { job } })));
}

it("keeps running and unsaved jobs in both windows after more than 200 terminal events", async () => {
  state.list.mockResolvedValue([retained, running]);
  const main = renderHook(useCapabilityJobs);
  const companion = renderHook(useCapabilityJobs);
  await waitFor(() => expect(companion.result.current.jobs).toHaveLength(2));
  act(publishCompletedHistory);
  for (const view of [main, companion]) {
    expect(view.result.current.jobs).toContainEqual(retained);
    expect(view.result.current.jobs).toContainEqual(running);
    expect(view.result.current.jobs).toHaveLength(202);
    expect(view.result.current.jobs.some((job) => job.id === "completed-0")).toBe(false);
  }
  // A successful retry replaces the retained state rather than pinning it forever.
  act(() =>
    state.listeners.forEach((fn) => fn({ payload: { job: { ...retained, error: null } } })),
  );
  expect(main.result.current.jobs.find((job) => job.id === retained.id)?.error).toBeNull();
  expect(main.result.current.jobs).toHaveLength(201);
});

it("caps only resolved history when loading a snapshot", async () => {
  state.list.mockResolvedValue([...completedHistory, retained, running]);
  const view = renderHook(useCapabilityJobs);
  await waitFor(() => expect(view.result.current.jobs).not.toHaveLength(0));
  expect(view.result.current.jobs).toHaveLength(202);
  expect(view.result.current.jobs).toContainEqual(retained);
  expect(view.result.current.jobs).toContainEqual(running);
});

it("keeps Retry, Discard and Cancel controls connected after history churn", async () => {
  state.list.mockResolvedValue([retained, running]);
  render(<CapabilityJobs />);
  await screen.findByRole("button", { name: "Retry save" });
  act(publishCompletedHistory);
  expect(screen.getByText("Keep this unsaved answer")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Retry save" }));
  fireEvent.click(screen.getByRole("button", { name: "Discard result" }));
  fireEvent.click(screen.getByRole("button", { name: "Cancel operation" }));
  expect(state.resolve).toHaveBeenCalledWith("retained", false);
  expect(state.resolve).toHaveBeenCalledWith("retained", true);
  expect(state.cancel).toHaveBeenCalledWith("job");
});
it("reconciles both window observers without a stale initial snapshot overwriting a completed result", async () => {
  const resolvers: ((v: CapabilityJob[]) => void)[] = [];
  state.list.mockImplementation(() => new Promise<CapabilityJob[]>((r) => resolvers.push(r)));
  const main = renderHook(useCapabilityJobs);
  const companion = renderHook(useCapabilityJobs);
  await waitFor(() => expect(resolvers).toHaveLength(2));
  const completed: CapabilityJob = {
    ...running,
    status: "completed",
    progress: 100,
    result: { type: "content", parts: [{ type: "reasoning-summary", text: "done" }] },
    updatedAt: 2,
  };
  act(() => state.listeners.forEach((fn) => fn({ payload: { job: completed } })));
  await act(async () => {
    resolvers.forEach((fn) => fn([running]));
  });
  expect(main.result.current.jobs).toEqual([completed]);
  expect(companion.result.current.jobs).toEqual([completed]);
  main.unmount();
  companion.unmount();
  expect(state.listeners).toHaveLength(0);
});
