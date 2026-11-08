import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { ScheduleState } from "@/bindings";
const native = vi.hoisted(() => ({
  state: vi.fn(async (): Promise<ScheduleState> => ({
    schedules: [
      {
        id: "s",
        conversationId: "c",
        title: "Owned",
        prompt: "Read",
        intervalMinutes: 60,
        nextAt: 0,
        paused: false,
        catchUp: true,
        ownerWindow: "main",
      },
    ],
    runs: [],
    active: [],
  })),
  action: vi.fn(async () => {}),
}));
vi.mock("@/lib/tauri", () => ({
  api: { scheduleState: native.state, scheduleAction: native.action },
  errorMessage: String,
}));
import { ScheduledWork } from "./ScheduledWork";
it("offers one explicit catch-up in both independently mounted surfaces", async () => {
  const main = render(<ScheduledWork />);
  await screen.findByRole("button", { name: "Run one catch-up" });
  fireEvent.click(screen.getByRole("button", { name: "Run one catch-up" }));
  await waitFor(() => expect(native.action).toHaveBeenCalledWith({ type: "catchUp", id: "s" }));
  main.unmount();
  render(<ScheduledWork />);
  expect(await screen.findByRole("button", { name: "Skip missed work" })).toBeInTheDocument();
});
it("renders and resolves the exact scheduled approval in either window", async () => {
  native.state.mockResolvedValue({
    schedules: [],
    runs: [],
    active: [
      {
        runId: "native-run",
        conversationId: "c",
        ownerWindow: "main",
        assistantMessageId: "a",
        userMessageId: "u",
        provider: "openai",
        model: "fixture",
        lastSeq: 2,
        parts: [],
        context: null,
        runtime: null,
        usage: null,
        terminal: null,
        approvals: [
          {
            type: "tool.approval_required",
            toolCallId: "call",
            approvalId: "approval",
            paramsHash: "exact-hash",
            expiresAt: 9999999999999,
            preview: {
              action: "Call MCP",
              target: "Owned service",
              effect: "Writes the reviewed item",
              params: [{ label: "Exact arguments", value: '{"item":"owned"}' }],
              diff: null,
            },
          },
        ],
      },
    ],
  });
  for (const decision of ["approve", "reject"] as const) {
    const surface = render(<ScheduledWork />);
    expect(await screen.findByText('Exact arguments: {"item":"owned"}')).toBeInTheDocument();
    fireEvent.click(
      screen.getByRole("button", {
        name: decision === "approve" ? "Approve scheduled action" : "Reject scheduled action",
      }),
    );
    await waitFor(() =>
      expect(native.action).toHaveBeenCalledWith({
        type: "decide",
        id: "native-run",
        approvalId: "approval",
        toolCallId: "call",
        paramsHash: "exact-hash",
        decision,
      }),
    );
    surface.unmount();
  }
});

it.each([
  { surface: "main", manage: false },
  { surface: "companion", manage: false },
  { surface: "Settings", manage: true },
])("shows the native write diff before approval in $surface", async ({ manage }) => {
  native.action.mockClear();
  native.state.mockResolvedValue({
    schedules: [],
    runs: [],
    active: [
      {
        runId: "scheduled-write-run",
        conversationId: "saved-chat",
        ownerWindow: "main",
        assistantMessageId: "assistant-write",
        userMessageId: "scheduled-prompt",
        provider: "openai",
        model: "fixture",
        lastSeq: 2,
        parts: [],
        context: null,
        runtime: null,
        usage: null,
        terminal: null,
        approvals: [
          {
            type: "tool.approval_required",
            toolCallId: "native-write-call",
            approvalId: "native-write-approval",
            paramsHash: "canonical-write-hash",
            expiresAt: 9999999999999,
            preview: {
              action: "Overwrite file",
              target: "notes/agenda.md",
              effect: "Replaces the current contents of notes/agenda.md with the shown version.",
              params: [
                { label: "Path", value: "notes/agenda.md" },
                { label: "Size", value: "68 bytes" },
                { label: "Lines", value: "+2 / -1" },
              ],
              diff: {
                unified: [
                  "--- notes/agenda.md",
                  "+++ notes/agenda.md",
                  "@@ -1 +1,2 @@",
                  "-old private plan",
                  "+new reviewed plan",
                  "+<script>window.untrusted = true</script>",
                ].join("\n"),
                added: 2,
                removed: 1,
                isNewFile: false,
                truncated: true,
              },
            },
          },
        ],
      },
    ],
  });
  const view = render(<ScheduledWork manage={manage} />);
  const diff = await screen.findByLabelText("Proposed changes");
  expect(within(diff).getByText("-old private plan")).toBeVisible();
  expect(within(diff).getByText("+new reviewed plan")).toBeVisible();
  expect(within(diff).getByText("+<script>window.untrusted = true</script>")).toBeVisible();
  expect(view.container.querySelector("script")).toBeNull();
  expect(screen.getByText("+2", { exact: true })).toBeVisible();
  expect(screen.getByText("−1", { exact: true })).toBeVisible();
  expect(within(diff).getByText(/diff truncated/)).toBeVisible();
  expect(screen.getByText(/Reject.*request a smaller change.*full content/i)).toBeVisible();
  const approve = screen.getByRole("button", { name: "Approve scheduled action" });
  expect(diff.compareDocumentPosition(approve) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  fireEvent.click(approve);
  await waitFor(() =>
    expect(native.action).toHaveBeenCalledWith({
      type: "decide",
      id: "scheduled-write-run",
      approvalId: "native-write-approval",
      toolCallId: "native-write-call",
      paramsHash: "canonical-write-hash",
      decision: "approve",
    }),
  );
});
