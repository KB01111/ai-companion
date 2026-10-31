import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ list: vi.fn(), retry: vi.fn(), discard: vi.fn() }));
vi.mock("@/lib/tauri", () => ({
  api: { listUnsavedRuns: h.list, retryRunSave: h.retry, discardRunResult: h.discard },
  errorMessage: (e: Error) => e.message,
}));
import { UnsavedAnswers } from "./UnsavedAnswers";

beforeEach(() => {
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
