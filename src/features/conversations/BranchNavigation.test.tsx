import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { BranchPage } from "@/bindings";
import type * as AssistantUi from "@assistant-ui/react";
import { conversation } from "../../../tests/fixtures";
const h = vi.hoisted(() => ({
  selectBranch: vi.fn(),
  forkConversation: vi.fn(),
  loadBranchPage: vi.fn(),
  import: vi.fn(),
  switch: vi.fn(),
  reload: vi.fn(),
}));
vi.mock("@/lib/tauri", () => ({ api: h, errorMessage: String }));
vi.mock("@assistant-ui/react", async (importOriginal) => ({
  ...(await importOriginal<typeof AssistantUi>()),
  useAui: () => ({
    threadListItem: () => ({ getState: () => ({ remoteId: "conv1" }) }),
    thread: () => ({ getState: () => ({ isRunning: false }), import: h.import }),
    threads: () => ({ reload: h.reload, switchToThread: h.switch }),
  }),
  useAuiState: (select: (state: unknown) => unknown) =>
    select({ threadListItem: { remoteId: "conv1" }, thread: { isRunning: false } }),
}));
import { BranchNavigation } from "./BranchNavigation";
import { historyPages } from "@/runtime/paged-history";
const page: BranchPage = {
  conversation: conversation(),
  messages: [],
  headId: "one",
  nextCursor: "earlier",
  branches: [
    { id: "one", createdAt: 1 },
    { id: "two", createdAt: 2 },
  ],
};
beforeEach(() => {
  Object.values(h).forEach((fn) => fn.mockReset());
  h.selectBranch.mockResolvedValue(undefined);
  h.reload.mockResolvedValue(undefined);
  historyPages.set({ conv1: page });
});
it("restores the persisted branch selection and switches with metadata before importing its page", async () => {
  h.loadBranchPage.mockResolvedValue({ ...page, headId: "two", nextCursor: null });
  render(<BranchNavigation />);
  expect(screen.getByLabelText("Selected branch")).toHaveValue("one");
  await userEvent.selectOptions(screen.getByLabelText("Selected branch"), "two");
  await waitFor(() => expect(h.import).toHaveBeenCalled());
  expect(h.selectBranch).toHaveBeenCalledWith("conv1", "two");
  expect(screen.getByLabelText("Selected branch")).toHaveValue("two");
  expect(h.loadBranchPage).toHaveBeenCalledTimes(1);
});
it("forks the selected head into an independently opened conversation", async () => {
  h.forkConversation.mockResolvedValue(conversation({ id: "fork" }));
  render(<BranchNavigation />);
  await userEvent.click(screen.getByRole("button", { name: "New chat from branch" }));
  await waitFor(() => expect(h.switch).toHaveBeenCalledWith("fork"));
  expect(h.forkConversation).toHaveBeenCalledWith("conv1", "one");
});
it("moves keyboard focus to the next branch control after the final earlier page", async () => {
  h.loadBranchPage.mockResolvedValue({ ...page, nextCursor: null });
  render(<BranchNavigation />);
  await userEvent.click(screen.getByRole("button", { name: "Load earlier messages" }));
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "Load earlier messages" })).not.toBeInTheDocument(),
  );
  await waitFor(() => expect(screen.getByLabelText("Selected branch")).toHaveFocus());
});
