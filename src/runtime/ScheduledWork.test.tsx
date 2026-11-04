import { fireEvent, render, screen, waitFor } from "@testing-library/react";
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
