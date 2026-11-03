import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { CapabilityJob } from "@/bindings";
const state = vi.hoisted(() => ({
  listeners: [] as ((e: { payload: { job: CapabilityJob } }) => void)[],
  list: vi.fn(),
}));
vi.mock("@/bindings", () => ({
  events: {
    capabilityJobChanged: {
      listen: vi.fn(async (cb: (e: { payload: { job: CapabilityJob } }) => void) => {
        state.listeners.push(cb);
        return () => {
          state.listeners = state.listeners.filter((v) => v !== cb);
        };
      }),
    },
  },
}));
vi.mock("@/lib/tauri", () => ({
  api: { listCapabilityJobs: (...a: unknown[]) => state.list(...a) },
  errorMessage: (e: unknown) => String(e),
}));
import { useCapabilityJobs } from "./capability-jobs";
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
