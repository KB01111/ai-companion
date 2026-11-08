import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { visibilityStore } from "@/features/window-controls/window-state";

const h = vi.hoisted(() => ({ list: vi.fn(), retry: vi.fn(), discard: vi.fn() }));
vi.mock("@/lib/tauri", () => ({
  api: { listUnsavedRuns: h.list, retryRunSave: h.retry, discardRunResult: h.discard },
  errorMessage: (e: Error) => e.message,
}));
import { UnsavedAnswers } from "./UnsavedAnswers";
import { unsavedRevision } from "./shared-state";
import { forgetTemporaryChat } from "./temporary-lifecycle";
import { runtimeProgress } from "./context-notices";

beforeEach(() => {
  runtimeProgress.set({});
  visibilityStore.set(false);
  h.list.mockReset().mockResolvedValue([
    {
      runId: "r1",
      error: "disk full",
      message: {
        id: "a1",
        conversationId: "c1",
        parts: [{ type: "text", text: "Retained answer" }],
      },
    },
  ]);
  h.retry.mockReset().mockRejectedValue(new Error("still full"));
  h.discard.mockReset().mockResolvedValue(undefined);
});
it("purges retained temporary text in hidden windows and rejects late snapshots", async () => {
  const retained = {
    runId: "temporary-retained",
    error: "save failed",
    message: {
      id: "a",
      conversationId: "temporary-retained-close",
      parts: [{ type: "text", text: "private temporary answer" }],
    },
  };
  h.list.mockResolvedValue([retained]);
  render(<UnsavedAnswers />);
  expect(await screen.findByDisplayValue("private temporary answer")).toBeInTheDocument();
  act(() => forgetTemporaryChat(retained.message.conversationId));
  expect(screen.queryByDisplayValue("private temporary answer")).not.toBeInTheDocument();
  act(() => unsavedRevision.update((n) => n + 1));
  await waitFor(() => expect(h.list).toHaveBeenCalledTimes(2));
  expect(screen.queryByDisplayValue("private temporary answer")).not.toBeInTheDocument();
});

it("refreshes a hidden window immediately when another window resolves an unsaved answer", async () => {
  runtimeProgress.set({
    c1: { engine: "prime", profileId: "personal", phase: "unsaved", subagents: [] },
  });
  render(<UnsavedAnswers />);
  expect(await screen.findByDisplayValue("Retained answer")).toBeInTheDocument();
  h.list.mockResolvedValue([]);
  act(() => unsavedRevision.update((revision) => revision + 1));
  await waitFor(() => expect(screen.queryByText("Answer not saved")).not.toBeInTheDocument());
  expect(h.retry).not.toHaveBeenCalled();
  expect(h.discard).not.toHaveBeenCalled();
  expect(runtimeProgress.get().c1).toBeNull();
});

it("does not clear unsaved progress on refresh failure or when a newer run updates during refresh", async () => {
  const old = { engine: "prime", profileId: "personal", phase: "unsaved" as const, subagents: [] };
  runtimeProgress.set({ c1: old });
  h.list.mockRejectedValueOnce(new Error("Recovery offline"));
  const first = render(<UnsavedAnswers />);
  expect(await screen.findByText("Recovery offline")).toBeInTheDocument();
  expect(runtimeProgress.get().c1).toBe(old);
  first.unmount();
  let finish!: (pending: never[]) => void;
  h.list.mockImplementationOnce(
    () =>
      new Promise<never[]>((done) => {
        finish = done;
      }),
  );
  render(<UnsavedAnswers />);
  const newer = { ...old };
  act(() => {
    runtimeProgress.set({ c1: newer });
    finish([]);
  });
  await waitFor(() => expect(h.list).toHaveBeenCalledTimes(2));
  await act(async () => {
    await Promise.resolve();
  });
  expect(runtimeProgress.get().c1).toBe(newer);
});

it("recovers retained answers after mounting and only retries persistence", async () => {
  render(<UnsavedAnswers />);
  expect(await screen.findByText("Answer not saved")).toBeInTheDocument();
  expect(screen.getByDisplayValue("Retained answer")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Retry save" }));
  await waitFor(() => expect(h.retry).toHaveBeenCalledWith("r1"));
  expect(await screen.findByText("still full")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Discard answer" }));
  await waitFor(() => expect(h.discard).toHaveBeenCalledWith("r1"));
});

it("keeps a failed answer available across remounts, then reconciles after saving", async () => {
  const first = render(<UnsavedAnswers />);
  expect(await screen.findByDisplayValue("Retained answer")).toBeInTheDocument();
  first.unmount();
  const resolved = vi.fn().mockResolvedValue(undefined);
  render(<UnsavedAnswers onResolved={resolved} />);
  expect(await screen.findByDisplayValue("Retained answer")).toBeInTheDocument();
  h.retry.mockImplementationOnce(async () => {
    h.list.mockResolvedValue([]);
  });
  fireEvent.click(screen.getByRole("button", { name: "Retry save" }));
  await waitFor(() => expect(resolved).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(screen.queryByText("Answer not saved")).not.toBeInTheDocument());
  expect(h.discard).not.toHaveBeenCalled();
});

it("copies the retained answer without saving or discarding it", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  render(<UnsavedAnswers />);
  fireEvent.click(await screen.findByRole("button", { name: "Copy answer" }));
  await waitFor(() => expect(writeText).toHaveBeenCalledWith("Retained answer"));
  expect(h.retry).not.toHaveBeenCalled();
  expect(h.discard).not.toHaveBeenCalled();
});

it("shows a loading failure even when no retained answers have loaded", async () => {
  h.list.mockRejectedValue(new Error("Recovery unavailable"));
  render(<UnsavedAnswers />);
  expect(await screen.findByText("Recovery unavailable")).toBeInTheDocument();
  expect(screen.queryByText("Answer not saved")).not.toBeInTheDocument();
});

it("clears a transient loading error after the next successful refresh", async () => {
  visibilityStore.set(true);
  h.list.mockRejectedValueOnce(new Error("Recovery unavailable")).mockResolvedValue([]);
  render(<UnsavedAnswers />);
  expect(await screen.findByText("Recovery unavailable")).toBeInTheDocument();
  await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument(), {
    timeout: 2500,
  });
});
