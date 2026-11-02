import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { conversation } from "../../../tests/fixtures";
const { page, switchTo, rename, remove } = vi.hoisted(() => ({
  page: vi.fn(),
  switchTo: vi.fn(),
  rename: vi.fn(),
  remove: vi.fn(),
}));
vi.mock("@/lib/tauri", () => ({
  api: { conversationPage: page, renameConversation: rename, deleteConversation: remove },
  errorMessage: (e: Error) => e.message,
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({ threads: () => ({ switchToThread: switchTo }) }),
  useAuiState: () => "conv1",
}));
import { ConversationSearch } from "./ConversationSearch";
beforeEach(() => {
  page.mockReset();
  switchTo.mockReset();
  rename.mockReset().mockResolvedValue(undefined);
  remove.mockReset().mockResolvedValue(undefined);
});
it("renames and deletes a searched conversation without requiring it in the loaded thread list", async () => {
  page.mockResolvedValue({
    conversations: [conversation({ id: "outside", title: "Old title" })],
    nextCursor: null,
  });
  render(<ConversationSearch query="title" />);
  await userEvent.click(await screen.findByRole("button", { name: "Rename Old title" }));
  const input = screen.getByRole("textbox", { name: "Rename conversation" });
  await userEvent.clear(input);
  await userEvent.type(input, "Updated title{Enter}");
  await screen.findByRole("button", { name: "Updated title" });
  expect(rename).toHaveBeenCalledWith("outside", "Updated title");
  await userEvent.click(screen.getByRole("button", { name: "Delete Updated title" }));
  expect(remove).toHaveBeenCalledWith("outside");
  await screen.findByText("No conversations found");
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
