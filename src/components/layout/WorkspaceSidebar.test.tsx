import { useState } from "react";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import {
  AssistantRuntimeProvider,
  useAuiState,
  useLocalRuntime,
  useRemoteThreadListRuntime,
} from "@assistant-ui/react";
import { api } from "@/lib/tauri";
import { threadListAdapter } from "@/runtime/thread-adapters";
import { conversation } from "../../../tests/fixtures";
import { WorkspaceSidebar } from "./WorkspaceSidebar";

function Selection() {
  const selected = useAuiState((s) => s.threadListItem.remoteId);
  return <output aria-label="Selected conversation">{selected}</output>;
}

function useThreadRuntime() {
  return useLocalRuntime({ run: async () => ({ content: [] }) });
}

function Harness() {
  const [collapsed, setCollapsed] = useState(true);
  const runtime = useRemoteThreadListRuntime({
    runtimeHook: useThreadRuntime,
    adapter: threadListAdapter,
  });
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <WorkspaceSidebar collapsed={collapsed} onToggleCollapsed={() => setCollapsed((v) => !v)} />
      <Selection />
    </AssistantRuntimeProvider>
  );
}

afterEach(() => vi.restoreAllMocks());

it("shows a compact thread's title on focus and opens the selected conversation", async () => {
  vi.spyOn(api, "conversationPage").mockResolvedValue({
    conversations: [conversation({ id: "sidebar-thread", title: "Planning a trip" })],
    nextCursor: null,
  });
  render(<Harness />);
  const thread = await screen.findByRole("button", { name: "Planning a trip" });
  // Tab through the rail so the tooltip is exercised as a keyboard user sees it.
  const user = userEvent.setup();
  for (let i = 0; i < 4; i++) await user.tab();
  expect(thread).toHaveFocus();
  expect(await screen.findByRole("tooltip", { name: "Planning a trip" })).toBeInTheDocument();
  await user.click(thread);
  await waitFor(() =>
    expect(screen.getByLabelText("Selected conversation")).toHaveTextContent("sidebar-thread"),
  );
  expect(screen.queryByRole("button", { name: "More options" })).not.toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Expand sidebar" }));
  expect(screen.getByRole("button", { name: "Planning a trip" })).toBe(thread);
  expect(screen.getByRole("button", { name: "More options" })).toBeInTheDocument();
  expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
});

it("expands and focuses search from the icon rail and keeps footer actions labeled", async () => {
  vi.spyOn(api, "conversationPage").mockResolvedValue({ conversations: [], nextCursor: null });
  const showCompanion = vi.spyOn(api, "showCompanion").mockResolvedValue(undefined);
  render(<Harness />);
  const sidebar = screen.getByRole("complementary", { name: "Conversation navigation" });
  fireEvent.click(within(sidebar).getByRole("button", { name: "Open companion" }));
  expect(showCompanion).toHaveBeenCalledOnce();
  fireEvent.click(within(sidebar).getByRole("button", { name: "Search conversations" }));
  await waitFor(() =>
    expect(screen.getByRole("searchbox", { name: "Search threads" })).toHaveFocus(),
  );
  expect(screen.getByRole("button", { name: "Collapse sidebar" })).toHaveAttribute(
    "aria-expanded",
    "true",
  );
});

it("preserves the new-conversation slot through TooltipTrigger when collapsed", () => {
  vi.spyOn(api, "conversationPage").mockResolvedValue({ conversations: [], nextCursor: null });
  render(<Harness />);
  const sidebar = screen.getByRole("complementary", { name: "Conversation navigation" });
  const newChat = within(sidebar).getByRole("button", { name: "New conversation" });
  expect(newChat).toHaveAttribute("data-slot", "aui_thread-list-new");
});
