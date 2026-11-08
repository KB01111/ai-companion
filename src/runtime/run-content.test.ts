import { describe, expect, it, vi } from "vitest";

import type { AgentEventPayload } from "@/bindings";
import { AgUiTranslator } from "@/copilot/ag-ui";

import { run, writePreview } from "../../tests/fixtures";
import { fromBackendParts, RunContent, type ContentPart } from "./run-content";

/** Feed backend events through the real translator into RunContent, like the adapter does. */
function fold(payloads: AgentEventPayload[], content = new RunContent()) {
  const translator = new AgUiTranslator("thread1", "run1");
  const snapshots: ContentPart[][] = [];
  for (const e of run(payloads)) {
    for (const out of translator.translate(e)) {
      if (content.apply(out)) snapshots.push(content.snapshot());
    }
  }
  return { content, snapshots };
}

describe("RunContent", () => {
  it("retains typed non-text content instead of misclassifying it as a tool call", () => {
    const part = { type: "reasoning-summary", text: "Compared options" } as const;
    expect(fromBackendParts([part])).toEqual([
      { type: "data", name: "helios-content", data: part },
    ]);
  });
  it("accumulates streamed text cumulatively, as assistant-ui expects", () => {
    const { snapshots } = fold([
      { type: "message.delta", text: "Hel" },
      { type: "message.delta", text: "lo, " },
      { type: "message.delta", text: "world" },
    ]);
    expect(snapshots.map((s) => (s[0] as { text: string }).text)).toEqual([
      "Hel",
      "Hello, ",
      "Hello, world",
    ]);
  });

  it("keeps unchanged parts referentially stable while the tail streams", () => {
    const content = new RunContent();
    const apply = (e: object) => content.apply(e as never);
    apply({ type: "TEXT_MESSAGE_START", messageId: "m1" });
    apply({ type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Intro" });
    apply({ type: "TOOL_CALL_START", toolCallId: "c1", toolCallName: "list_directory" });
    apply({ type: "TEXT_MESSAGE_START", messageId: "m2" });
    apply({ type: "TEXT_MESSAGE_CONTENT", messageId: "m2", delta: "Tail" });
    const before = content.snapshot();

    apply({ type: "TEXT_MESSAGE_CONTENT", messageId: "m2", delta: " grows" });
    const after = content.snapshot();

    expect(after[0]).toBe(before[0]); // already finished parts are not re-rendered
    expect(after[1]).toBe(before[1]);
    expect(after[2]).not.toBe(before[2]);
    expect(after[2]).toEqual({ type: "text", text: "Tail grows" });
  });

  it("builds a tool call from its start, arguments and result, tolerating half-written JSON", () => {
    const content = new RunContent();
    content.apply({
      type: "TOOL_CALL_START",
      toolCallId: "c1",
      toolCallName: "read_text_file",
    });
    content.apply({ type: "TOOL_CALL_ARGS", toolCallId: "c1", delta: '{"path":"a' });
    expect((content.snapshot()[0] as { args: unknown }).args).toEqual({});
    content.apply({ type: "TOOL_CALL_ARGS", toolCallId: "c1", delta: '.txt"}' });
    content.apply({ type: "TOOL_CALL_RESULT", toolCallId: "c1", content: '{"bytes":3}' });
    expect(content.snapshot()[0]).toMatchObject({
      type: "tool-call",
      toolName: "read_text_file",
      args: { path: "a.txt" },
      argsText: '{"path":"a.txt"}',
      result: { bytes: 3 },
    });
  });

  it("marks a tool whose execution failed as an error", () => {
    const { content } = fold([
      {
        type: "tool.proposed",
        toolCallId: "c1",
        toolName: "write_text_file",
        args: {},
        argsText: "{}",
      },
      { type: "tool.failed", toolCallId: "c1", kind: "denied", message: "Not allowed" },
    ]);
    expect(content.snapshot()[0]).toMatchObject({
      isError: true,
      result: { error: "Not allowed" },
    });
  });

  it("reports approvals, tool starts and failures to the side-effect hooks", () => {
    const effects = { onApproval: vi.fn(), onToolStarted: vi.fn(), onToolFailed: vi.fn() };
    fold(
      [
        {
          type: "tool.approval_required",
          toolCallId: "c1",
          approvalId: "ap",
          paramsHash: "h",
          preview: writePreview,
          expiresAt: 5,
        },
        { type: "tool.started", toolCallId: "c1" },
        { type: "tool.failed", toolCallId: "c1", kind: "error", message: "boom" },
      ],
      new RunContent(effects),
    );
    expect(effects.onApproval).toHaveBeenCalledWith(
      expect.objectContaining({ approvalId: "ap", paramsHash: "h" }),
    );
    expect(effects.onToolStarted).toHaveBeenCalledWith("c1");
    expect(effects.onToolFailed).toHaveBeenCalledWith({
      toolCallId: "c1",
      kind: "error",
      message: "boom",
    });
  });

  it("keeps the actual partial output when a completed execution reports failure", () => {
    const result = { stdout: "printed before failure", stderr: "test failed", exitCode: 1 };
    const { content } = fold([
      {
        type: "tool.proposed",
        toolCallId: "partial",
        toolName: "python_repl",
        args: {},
        argsText: "{}",
      },
      { type: "tool.failed", toolCallId: "partial", kind: "error", message: "test failed", result },
    ]);
    expect(content.snapshot()[0]).toMatchObject({ isError: true, result });
  });

  it("does not treat approvals or usage as visible content changes", () => {
    const content = new RunContent();
    const translator = new AgUiTranslator("t", "run1");
    const changed = run([
      {
        type: "tool.approval_required",
        toolCallId: "c1",
        approvalId: "ap",
        paramsHash: "h",
        preview: writePreview,
        expiresAt: 5,
      },
      { type: "usage.updated", usage: { inputTokens: 1, outputTokens: 2 } },
    ]).flatMap((e) => translator.translate(e).map((out) => content.apply(out)));
    expect(changed).toEqual([false, false]);
    expect(content.usage).toEqual({ inputTokens: 1, outputTokens: 2 });
  });

  it("prefers the backend's final parts over the streamed snapshot, so nothing is lost or doubled", () => {
    const { content } = fold([
      { type: "message.delta", text: "streamed" },
      {
        type: "run.completed",
        parts: [{ type: "text", text: "authoritative" }],
        title: null,
        finishReason: "stop",
      },
    ]);
    expect(content.snapshot()).toEqual([{ type: "text", text: "streamed" }]);
    expect(content.reconciled()).toEqual([{ type: "text", text: "authoritative" }]);
    expect(content.final?.outcome).toBe("completed");
  });

  it("falls back to the streamed content when the run ended without a final event", () => {
    const { content } = fold([{ type: "message.delta", text: "partial" }]);
    expect(content.reconciled()).toEqual([{ type: "text", text: "partial" }]);
  });

  it("ignores events for ids it never saw", () => {
    const content = new RunContent();
    expect(content.apply({ type: "TEXT_MESSAGE_CONTENT", messageId: "nope", delta: "x" })).toBe(
      false,
    );
    expect(content.apply({ type: "TOOL_CALL_ARGS", toolCallId: "nope", delta: "{}" })).toBe(false);
    expect(content.apply({ type: "TOOL_CALL_RESULT", toolCallId: "nope", content: "1" })).toBe(
      false,
    );
    expect(content.snapshot()).toEqual([]);
  });

  it("lists every tool call it has seen", () => {
    const { content } = fold([
      { type: "tool.proposed", toolCallId: "c1", toolName: "a", args: {}, argsText: "{}" },
      { type: "tool.proposed", toolCallId: "c2", toolName: "b", args: {}, argsText: "{}" },
    ]);
    expect(content.toolCallIds()).toEqual(["c1", "c2"]);
  });
});

describe("fromBackendParts", () => {
  it("restores stored text and tool calls, leaving out empty results", () => {
    expect(
      fromBackendParts([
        { type: "text", text: "hi" },
        {
          type: "tool-call",
          toolCallId: "c1",
          toolName: "t",
          args: { a: 1 },
          argsText: '{"a":1}',
          result: null,
        },
        {
          type: "tool-call",
          toolCallId: "c2",
          toolName: "t",
          args: {},
          argsText: "{}",
          result: { ok: true },
          isError: true,
        },
      ]),
    ).toEqual([
      { type: "text", text: "hi" },
      { type: "tool-call", toolCallId: "c1", toolName: "t", args: { a: 1 }, argsText: '{"a":1}' },
      {
        type: "tool-call",
        toolCallId: "c2",
        toolName: "t",
        args: {},
        argsText: "{}",
        result: { ok: true },
        isError: true,
      },
    ]);
  });
});
