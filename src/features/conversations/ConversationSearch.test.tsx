import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { conversation } from "../../../tests/fixtures";
const { page, switchTo } = vi.hoisted(() => ({ page: vi.fn(), switchTo: vi.fn() }));
vi.mock("@/lib/tauri", () => ({
  api: { conversationPage: page },
  errorMessage: (e: Error) => e.message,
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({ threads: () => ({ switchToThread: switchTo }) }),
}));
import { ConversationSearch } from "./ConversationSearch";
beforeEach(() => {
  page.mockReset();
  switchTo.mockReset();
});
it("renders and opens a database result outside the loaded runtime IDs and paginates", async () => {
  page
    .mockResolvedValueOnce({
      conversations: [conversation({ id: "unloaded", title: "Hidden match" })],
      nextCursor: "older",
    })
    .mockResolvedValueOnce({
      conversations: [conversation({ id: "ancient", title: "Older match" })],
      nextCursor: null,
    });
  render(<ConversationSearch query="match" />);
  await userEvent.click(await screen.findByRole("button", { name: "Hidden match" }));
  expect(switchTo).toHaveBeenCalledWith("unloaded");
  await userEvent.click(screen.getByRole("button", { name: "More search results" }));
  await screen.findByRole("button", { name: "Older match" });
  expect(page).toHaveBeenLastCalledWith("match", "older");
  expect(screen.getByRole("button", { name: "Hidden match" })).toBeInTheDocument();
});
it("ignores a stale request after the search changes", async () => {
  let finish!: (v: unknown) => void;
  page
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve;
      }),
    )
    .mockResolvedValue({ conversations: [conversation({ title: "Current" })], nextCursor: null });
  const { rerender } = render(<ConversationSearch query="old" />);
  await waitFor(() => expect(page).toHaveBeenCalledWith("old"));
  rerender(<ConversationSearch query="new" />);
  await screen.findByRole("button", { name: "Current" });
  finish({ conversations: [conversation({ title: "Stale" })], nextCursor: null });
  await waitFor(() => expect(screen.queryByText("Stale")).not.toBeInTheDocument());
});
