import { describe, expect, it } from "vitest";

import { event, run, writePreview } from "../../tests/fixtures";
import { AgUiTranslator, CUSTOM } from "./ag-ui";

const types = (events: { type: string }[]) => events.map((e) => e.type);
const translate = (payloads: Parameters<typeof run>[0]) => {
  const t = new AgUiTranslator("thread1", "run1");
  return run(payloads).flatMap((e) => t.translate(e));
};
const custom = (events: readonly unknown[], name: string) =>
  (events as { type: string; name?: string; value: unknown }[]).find(
    (e) => e.type === "CUSTOM" && e.name === name,
  );

describe("AgUiTranslator", () => {
  it("reconciles an unsaved terminal answer as a persistence failure without requesting replay", () => {
    const out = translate([
      {
        type: "run.unsaved",
        message: "Answer not saved",
        parts: [{ type: "text", text: "keep me" }],
      },
    ]);
    expect(custom(out, CUSTOM.final)?.value).toMatchObject({
      outcome: "failed",
      parts: [{ type: "text", text: "keep me" }],
      error: { code: "database", retryable: false },
    });
    expect(types(out)).toContain("RUN_ERROR");
    expect(types(out)).not.toContain("RUN_FINISHED");
  });
  it("preserves the standard AG-UI wire envelopes without a client framework", () => {
    expect(
      translate([
        {
          type: "run.started",
          assistantMessageId: "a1",
          userMessageId: "u1",
          provider: "openai",
          model: "m",
        },
        { type: "message.delta", text: "Hi" },
        {
          type: "tool.proposed",
          toolCallId: "t1",
          toolName: "app_set_theme",
          args: { theme: "light" },
          argsText: '{"theme":"light"}',
        },
        { type: "tool.completed", toolCallId: "t1", result: { theme: "light" } },
        { type: "run.completed", parts: [], title: null, finishReason: "stop" },
      ]),
    ).toEqual([
      { type: "RUN_STARTED", threadId: "thread1", runId: "run1" },
      { type: "TEXT_MESSAGE_START", messageId: "run1:text:0", role: "assistant" },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "run1:text:0", delta: "Hi" },
      { type: "TEXT_MESSAGE_END", messageId: "run1:text:0" },
      { type: "TOOL_CALL_START", toolCallId: "t1", toolCallName: "app_set_theme" },
      { type: "TOOL_CALL_ARGS", toolCallId: "t1", delta: '{"theme":"light"}' },
      { type: "TOOL_CALL_END", toolCallId: "t1" },
      {
        type: "TOOL_CALL_RESULT",
        messageId: "run1:result:t1",
        toolCallId: "t1",
        content: '{"theme":"light"}',
        role: "tool",
      },
      {
        type: "CUSTOM",
        name: "companion.final",
        value: { outcome: "completed", parts: [], title: null, finishReason: "stop" },
      },
      { type: "RUN_FINISHED", threadId: "thread1", runId: "run1" },
    ]);
  });
  it("opens one text message for a burst of deltas and closes it when the step completes", () => {
    const out = translate([
      {
        type: "run.started",
        assistantMessageId: "a1",
        userMessageId: "u1",
        provider: "openai",
        model: "m",
      },
      { type: "message.delta", text: "Hel" },
      { type: "message.delta", text: "lo" },
      { type: "message.completed", finishReason: "stop" },
    ]);
    expect(types(out)).toEqual([
      "RUN_STARTED",
      "TEXT_MESSAGE_START",
      "TEXT_MESSAGE_CONTENT",
      "TEXT_MESSAGE_CONTENT",
      "TEXT_MESSAGE_END",
    ]);
    const content = out.filter((e) => e.type === "TEXT_MESSAGE_CONTENT") as unknown as {
      delta: string;
      messageId: string;
    }[];
    expect(content.map((c) => c.delta).join("")).toBe("Hello");
    expect(new Set(content.map((c) => c.messageId)).size).toBe(1);
  });

  it("closes the open text message before announcing a tool call, and starts a fresh one afterwards", () => {
    const out = translate([
      { type: "message.delta", text: "Let me look." },
      {
        type: "tool.proposed",
        toolCallId: "c1",
        toolName: "list_directory",
        args: {},
        argsText: "{}",
      },
      { type: "message.delta", text: "Done." },
    ]);
    expect(types(out)).toEqual([
      "TEXT_MESSAGE_START",
      "TEXT_MESSAGE_CONTENT",
      "TEXT_MESSAGE_END",
      "TOOL_CALL_START",
      "TOOL_CALL_ARGS",
      "TOOL_CALL_END",
      "TEXT_MESSAGE_START",
      "TEXT_MESSAGE_CONTENT",
    ]);
    const starts = out.filter((e) => e.type === "TEXT_MESSAGE_START") as unknown as {
      messageId: string;
    }[];
    expect(starts[0]?.messageId).not.toBe(starts[1]?.messageId);
  });

  it("carries approval requests as a custom event with the exact binding the user must echo", () => {
    const out = translate([
      {
        type: "tool.approval_required",
        toolCallId: "c1",
        approvalId: "ap1",
        paramsHash: "hash-1",
        preview: writePreview,
        expiresAt: 123,
      },
    ]);
    expect(custom(out, CUSTOM.approvalRequired)?.value).toEqual({
      toolCallId: "c1",
      approvalId: "ap1",
      paramsHash: "hash-1",
      preview: writePreview,
      expiresAt: 123,
    });
  });

  it("reports a failed tool both as a custom event and as a tool result the model-facing UI can show", () => {
    const out = translate([
      {
        type: "tool.failed",
        toolCallId: "c1",
        kind: "rejected",
        message: "The user rejected this.",
      },
    ]);
    expect(custom(out, CUSTOM.toolFailed)?.value).toEqual({
      toolCallId: "c1",
      kind: "rejected",
      message: "The user rejected this.",
    });
    const result = out.find((e) => e.type === "TOOL_CALL_RESULT") as unknown as {
      content: string;
      toolCallId: string;
    };
    expect(result.toolCallId).toBe("c1");
    expect(JSON.parse(result.content)).toEqual({ error: "The user rejected this." });
  });

  it("serialises tool results as JSON text", () => {
    const out = translate([
      { type: "tool.completed", toolCallId: "c1", result: { bytesWritten: 12 } },
    ]);
    const result = out[0] as unknown as { content: string };
    expect(JSON.parse(result.content)).toEqual({ bytesWritten: 12 });
  });

  it("finishes a successful run with the authoritative parts, then RUN_FINISHED", () => {
    const parts = [{ type: "text" as const, text: "Hi" }];
    const out = translate([
      { type: "message.delta", text: "Hi" },
      { type: "run.completed", parts, title: "Greeting", finishReason: "stop" },
    ]);
    expect(types(out).slice(-3)).toEqual(["TEXT_MESSAGE_END", "CUSTOM", "RUN_FINISHED"]);
    expect(custom(out, CUSTOM.final)?.value).toEqual({
      outcome: "completed",
      parts,
      title: "Greeting",
      finishReason: "stop",
    });
  });

  it("finishes a cancelled run without an error", () => {
    const out = translate([{ type: "run.cancelled", parts: [] }]);
    expect(types(out)).toEqual(["CUSTOM", "RUN_FINISHED"]);
    expect((custom(out, CUSTOM.final)?.value as { outcome: string }).outcome).toBe("cancelled");
  });

  it("turns a failed run into RUN_ERROR and keeps the partial parts and whether to offer a retry", () => {
    const parts = [{ type: "text" as const, text: "partial" }];
    const out = translate([
      { type: "run.failed", code: "rate_limited", message: "Slow down", retryable: true, parts },
    ]);
    expect(types(out)).toEqual(["CUSTOM", "RUN_ERROR"]);
    expect(custom(out, CUSTOM.final)?.value).toEqual({
      outcome: "failed",
      parts,
      error: { code: "rate_limited", message: "Slow down", retryable: true },
    });
  });

  it("announces interface-tool calls only through tool.proposed, never twice", () => {
    const t = new AgUiTranslator("thread1", "run1");
    expect(
      t.translate(
        event({
          type: "tool.frontend_call",
          toolCallId: "c1",
          toolName: "app_set_theme",
          args: {},
        }),
      ),
    ).toEqual([]);
  });

  it("forwards usage and tool-start notices as custom events", () => {
    const out = translate([
      { type: "tool.started", toolCallId: "c1" },
      { type: "usage.updated", usage: { inputTokens: 10, outputTokens: 5 } },
    ]);
    expect(custom(out, CUSTOM.toolStarted)?.value).toEqual({ toolCallId: "c1" });
    expect(custom(out, CUSTOM.usage)?.value).toEqual({ inputTokens: 10, outputTokens: 5 });
  });
});
