import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ApprovalRequiredValue } from "@/copilot/ag-ui";

import { writePreview } from "../../../tests/fixtures";

const resolveApproval = vi.fn();
vi.mock("@/lib/tauri", () => ({
  api: { resolveApproval: (...a: unknown[]) => resolveApproval(...a) },
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

import { awaitApproval, toolLiveStore } from "@/runtime/approvals-store";

import { ApprovalCard } from "./ApprovalCard";
import { visibilityStore } from "@/features/window-controls/window-state";

const approval = (over: Partial<ApprovalRequiredValue> = {}): ApprovalRequiredValue => ({
  toolCallId: "call_1",
  approvalId: "ap_1",
  paramsHash: "hash_1",
  preview: writePreview,
  expiresAt: Date.now() + 120_000,
  ...over,
});

beforeEach(() => {
  visibilityStore.set(true);
  toolLiveStore.set({});
  resolveApproval.mockReset().mockResolvedValue(undefined);
});

afterEach(() => vi.useRealTimers());

function show(a: ApprovalRequiredValue, props: { deciding?: boolean; error?: string } = {}) {
  awaitApproval(a);
  return render(
    <ApprovalCard
      toolCallId={a.toolCallId}
      approval={a}
      deciding={props.deciding ?? false}
      error={props.error}
    />,
  );
}

describe("ApprovalCard", () => {
  it("makes long exact parameter values inspectable rather than truncating them", () => {
    const value = "C:/" + "long-path/".repeat(80);
    show(approval({ preview: { ...writePreview, params: [{ label: "Path", value }] } }));
    const field = screen.getByText(value);
    expect(field).not.toHaveClass("truncate");
    expect(field).toHaveAttribute("tabindex", "0");
  });
  it("shows exactly what will happen: the action, the target, the effect, the parameters and the diff", () => {
    show(approval());
    const card = screen.getByRole("region", { name: "Approval required" });
    expect(card).toHaveTextContent("Create file: notes/out.txt");
    expect(card).toHaveTextContent("Creates notes/out.txt in your workspace.");
    expect(card).toHaveTextContent("21 bytes");
    expect(card).toHaveTextContent("hello from the model");
  });

  it("approves with the id and hash it displayed", async () => {
    show(approval());
    await userEvent.click(screen.getByRole("button", { name: /approve/i }));
    expect(resolveApproval).toHaveBeenCalledWith("ap_1", "call_1", "hash_1", "approve");
  });

  it("rejects the same way", async () => {
    show(approval());
    await userEvent.click(screen.getByRole("button", { name: /reject/i }));
    expect(resolveApproval).toHaveBeenCalledWith("ap_1", "call_1", "hash_1", "reject");
  });

  it("disables both buttons while a decision is being sent", () => {
    show(approval(), { deciding: true });
    expect(screen.getByRole("button", { name: /approve/i })).toBeDisabled();
    expect(screen.getByRole("button", { name: /reject/i })).toBeDisabled();
  });

  it("shows why a decision was refused", () => {
    show(approval(), { error: "That approval has expired." });
    expect(screen.getByRole("alert")).toHaveTextContent("That approval has expired.");
  });

  it("counts down, and once expired offers nothing to click", () => {
    vi.useFakeTimers();
    show(approval({ expiresAt: Date.now() + 3_000 }));
    expect(screen.getByText(/Expires in 0:03/)).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(1_000);
    });
    expect(screen.getByText(/Expires in 0:02/)).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(2_500);
    });
    expect(screen.getByText("Expired")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /approve/i })).toBeDisabled();
    expect(screen.getByRole("button", { name: /reject/i })).toBeDisabled();
  });

  it("renders a sandboxed-command approval with its policy visible", () => {
    show(
      approval({
        preview: {
          action: "Run sandboxed command",
          target: "cmd /c dir",
          params: [
            { label: "Command", value: "cmd /c dir" },
            { label: "Network", value: "Blocked" },
            { label: "Workspace", value: "Read-only" },
          ],
          effect: "Runs this command in a Windows process container.",
          diff: null,
        },
      }),
    );
    const card = screen.getByRole("region", { name: "Approval required" });
    expect(card).toHaveTextContent("Run sandboxed command: cmd /c dir");
    expect(card).toHaveTextContent("Blocked");
    expect(card).toHaveTextContent("Read-only");
  });
});
