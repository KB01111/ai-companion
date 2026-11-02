import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ApprovalRequiredValue } from "@/copilot/ag-ui";

import { writePreview } from "../../tests/fixtures";

const resolveApproval = vi.fn();
vi.mock("@/lib/tauri", () => ({
  api: { resolveApproval: (...a: unknown[]) => resolveApproval(...a) },
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

import {
  awaitApproval,
  decide,
  forgetTools,
  markFailed,
  markRunning,
  toolLiveStore,
} from "./approvals-store";

const approval: ApprovalRequiredValue = {
  toolCallId: "call_1",
  approvalId: "ap_1",
  paramsHash: "hash_1",
  preview: writePreview,
  expiresAt: Date.now() + 60_000,
};

beforeEach(() => {
  toolLiveStore.set({});
  resolveApproval.mockReset().mockResolvedValue(undefined);
});

describe("approvals store", () => {
  it("keeps identical provider tool IDs isolated by assistant message", async () => {
    awaitApproval(approval, "message-a");
    awaitApproval({ ...approval, approvalId: "ap_other", paramsHash: "other" }, "message-b");
    await decide("call_1", "approve", "message-a");
    expect(resolveApproval).toHaveBeenCalledWith("ap_1", "call_1", "hash_1", "approve");
    forgetTools(["call_1"], "message-a");
    await decide("call_1", "reject", "message-b");
    expect(resolveApproval).toHaveBeenLastCalledWith("ap_other", "call_1", "other", "reject");
  });
  it("does not resurrect an approval resolved by another window while this click was pending", async () => {
    awaitApproval(approval);
    let reject!: (error: Error) => void;
    resolveApproval.mockReturnValue(
      new Promise((_resolve, no) => {
        reject = no;
      }),
    );
    const deciding = decide("call_1", "approve");
    markRunning("call_1");
    reject(new Error("Already consumed"));
    await deciding;
    expect(toolLiveStore.get()["call_1"]).toEqual({ phase: "running" });
  });
  it("does not clear an in-flight decision when the snapshot repeats the same approval", async () => {
    awaitApproval(approval);
    let resolve!: () => void;
    resolveApproval.mockReturnValue(
      new Promise<void>((done) => {
        resolve = done;
      }),
    );
    const deciding = decide("call_1", "approve");
    awaitApproval(approval);
    expect(toolLiveStore.get()["call_1"]).toMatchObject({ deciding: true });
    resolve();
    await deciding;
  });
  it("relays the decision bound to the exact approval id and parameter hash that were shown", async () => {
    awaitApproval(approval);
    await decide("call_1", "approve");
    expect(resolveApproval).toHaveBeenCalledWith("ap_1", "call_1", "hash_1", "approve");
  });

  it("relays a rejection the same way", async () => {
    awaitApproval(approval);
    await decide("call_1", "reject");
    expect(resolveApproval).toHaveBeenCalledWith("ap_1", "call_1", "hash_1", "reject");
  });

  it("ignores a second click while the first decision is in flight", async () => {
    awaitApproval(approval);
    let release!: () => void;
    resolveApproval.mockReturnValue(new Promise<void>((r) => (release = r)));

    const first = decide("call_1", "approve");
    await decide("call_1", "reject"); // a fast second click
    release();
    await first;

    expect(resolveApproval).toHaveBeenCalledTimes(1);
    expect(resolveApproval).toHaveBeenCalledWith("ap_1", "call_1", "hash_1", "approve");
  });

  it("does nothing for a tool call that is not waiting for approval", async () => {
    await decide("unknown", "approve");
    markRunning("call_2");
    await decide("call_2", "approve");
    expect(resolveApproval).not.toHaveBeenCalled();
  });

  it("keeps the card actionable and shows the reason when the backend refuses the decision", async () => {
    awaitApproval(approval);
    resolveApproval.mockRejectedValue(new Error("That approval has expired."));
    await decide("call_1", "approve");
    expect(toolLiveStore.get()["call_1"]).toMatchObject({
      phase: "awaiting-approval",
      deciding: false,
      error: "That approval has expired.",
    });
  });

  it("moves through running and failed phases, and forgets finished tools", () => {
    awaitApproval(approval);
    markRunning("call_1");
    expect(toolLiveStore.get()["call_1"]).toEqual({ phase: "running" });
    markFailed({ toolCallId: "call_1", kind: "rejected", message: "no" });
    expect(toolLiveStore.get()["call_1"]).toMatchObject({ phase: "failed" });
    forgetTools(["call_1", "never-seen"]);
    expect(toolLiveStore.get()).toEqual({});
  });
});
