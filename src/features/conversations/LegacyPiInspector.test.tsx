import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { LegacyPiInspection } from "@/runtime/legacy-pi";
const { inspect } = vi.hoisted(() => ({ inspect: vi.fn() }));
vi.mock("@/runtime/legacy-pi", () => ({ inspectLegacyPi: inspect }));
import { LegacyPiInspector } from "./LegacyPiInspector";
const preserved: LegacyPiInspection = {
  status: "ready",
  truncated: false,
  records: [{ label: "Raw document checkpoint", raw: '{"text":"PRESERVED_RESULT"}' }],
};
beforeEach(() => inspect.mockReset().mockResolvedValue(preserved));
it("inspects only on explicit request, shows raw preserved state and offers no replay action", async () => {
  render(<LegacyPiInspector conversationId="chat" />);
  expect(inspect).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: /inspect old checkpoints/i }));
  expect(await screen.findByText(/PRESERVED_RESULT/)).toBeVisible();
  expect(inspect.mock.calls[0]?.[0]).toBe("chat");
  expect(screen.getByText(/fresh Prime run/)).toHaveTextContent(/no actions are replayed/i);
  expect(screen.queryByRole("button", { name: /continue|resume|replay/i })).not.toBeInTheDocument();
});
it("clears old ownership immediately and ignores a late result after changing chats", async () => {
  let resolve: (value: LegacyPiInspection) => void = () => {};
  inspect.mockImplementationOnce(
    () =>
      new Promise<LegacyPiInspection>((done) => {
        resolve = done;
      }),
  );
  const view = render(<LegacyPiInspector conversationId="old" />);
  await userEvent.click(screen.getByRole("button", { name: /inspect old checkpoints/i }));
  const signal = inspect.mock.calls[0]?.[1].signal as AbortSignal;
  view.rerender(<LegacyPiInspector conversationId="new" />);
  expect(signal.aborted).toBe(true);
  resolve(preserved);
  await waitFor(() => expect(screen.queryByText(/PRESERVED_RESULT/)).not.toBeInTheDocument());
  await userEvent.click(screen.getByRole("button", { name: /inspect old checkpoints/i }));
  expect(await screen.findByText(/PRESERVED_RESULT/)).toBeVisible();
  expect(inspect.mock.calls[1]?.[0]).toBe("new");
});
it("shows missing and unsupported storage honestly without changing it", async () => {
  inspect.mockResolvedValueOnce({ status: "missing", records: [], truncated: false });
  render(<LegacyPiInspector conversationId="chat" />);
  await userEvent.click(screen.getByRole("button", { name: /inspect old checkpoints/i }));
  expect(await screen.findByText(/no old Pi database/i)).toBeVisible();
  inspect.mockResolvedValueOnce({ status: "unsupported", records: [], truncated: false });
  await userEvent.click(screen.getByRole("button", { name: /inspect old checkpoints/i }));
  expect(await screen.findByText(/cannot safely inspect/i)).toBeVisible();
});
it("renders stored markup as text and labels a bounded result", async () => {
  inspect.mockResolvedValueOnce({
    ...preserved,
    truncated: true,
    records: [{ label: "Raw entry", raw: '<img src=x onerror="bad()">' }],
  });
  render(<LegacyPiInspector conversationId="chat" />);
  await userEvent.click(screen.getByRole("button", { name: /inspect old checkpoints/i }));
  expect(await screen.findByText(/<img/)).toBeVisible();
  expect(document.querySelector("img")).toBeNull();
  expect(screen.getByText(/display limit/i)).toBeVisible();
});
