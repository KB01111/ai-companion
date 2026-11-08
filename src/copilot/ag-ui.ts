/**
 * Translation of the Rust agent runtime's event protocol into AG-UI, the open agent-to-UI
 * wire protocol.
 *
 * Standard events carry the conversation (run lifecycle, text messages, tool calls and results).
 * Facts AG-UI has no standard event for, such as approvals and token usage, travel as `CUSTOM`
 * events named `companion.*`, so any AG-UI consumer can ignore them safely.
 */
import type { BaseEvent } from "./protocol";

import type { AgentEvent, ApprovalPreview, MessagePart, ToolFailureKind, Usage } from "@/bindings";

export const CUSTOM = {
  approvalRequired: "companion.approval_required",
  toolStarted: "companion.tool_started",
  toolFailed: "companion.tool_failed",
  usage: "companion.usage",
  final: "companion.final",
} as const;

export interface ApprovalRequiredValue {
  toolCallId: string;
  approvalId: string;
  paramsHash: string;
  preview: ApprovalPreview;
  expiresAt: number;
}

export interface ToolFailedValue {
  toolCallId: string;
  kind: ToolFailureKind;
  message: string;
}

export interface FinalValue {
  outcome: "completed" | "cancelled" | "failed";
  parts: MessagePart[];
  title?: string | null;
  finishReason?: string;
  error?: { code: string; message: string; retryable: boolean };
}

export type CustomPayloads = {
  [CUSTOM.approvalRequired]: ApprovalRequiredValue;
  [CUSTOM.toolStarted]: { toolCallId: string };
  [CUSTOM.toolFailed]: ToolFailedValue;
  [CUSTOM.usage]: Usage;
  [CUSTOM.final]: FinalValue;
};

function custom<N extends keyof CustomPayloads>(name: N, value: CustomPayloads[N]): BaseEvent {
  return { type: "CUSTOM", name, value };
}

/** Stateful because AG-UI text messages are explicitly opened and closed. */
export class AgUiTranslator {
  private openText: string | null = null;
  private textCount = 0;

  constructor(
    private readonly threadId: string,
    private readonly runId: string,
  ) {}

  translate(event: AgentEvent): BaseEvent[] {
    const p = event.payload;
    switch (p.type) {
      case "run.started":
        return [{ type: "RUN_STARTED", threadId: this.threadId, runId: this.runId }];

      case "message.delta": {
        const out: BaseEvent[] = [];
        if (this.openText === null) {
          this.openText = `${this.runId}:text:${this.textCount++}`;
          out.push({
            type: "TEXT_MESSAGE_START",
            messageId: this.openText,
            role: "assistant",
          });
        }
        out.push({ type: "TEXT_MESSAGE_CONTENT", messageId: this.openText, delta: p.text });
        return out;
      }

      case "message.completed":
        return this.closeText();

      case "tool.proposed":
        return [
          ...this.closeText(),
          {
            type: "TOOL_CALL_START",
            toolCallId: p.toolCallId,
            toolCallName: p.toolName,
          },
          { type: "TOOL_CALL_ARGS", toolCallId: p.toolCallId, delta: p.argsText },
          { type: "TOOL_CALL_END", toolCallId: p.toolCallId },
        ];

      case "tool.approval_required":
        return [
          custom(CUSTOM.approvalRequired, {
            toolCallId: p.toolCallId,
            approvalId: p.approvalId,
            paramsHash: p.paramsHash,
            preview: p.preview,
            expiresAt: p.expiresAt,
          }),
        ];

      // The tool itself is already announced by `tool.proposed`; the agent runs it.
      case "tool.frontend_call":
        return [];

      case "tool.started":
        return [custom(CUSTOM.toolStarted, { toolCallId: p.toolCallId })];

      case "tool.completed":
        return [this.toolResult(p.toolCallId, p.result)];

      case "tool.failed":
        return [
          custom(CUSTOM.toolFailed, { toolCallId: p.toolCallId, kind: p.kind, message: p.message }),
          this.toolResult(p.toolCallId, p.result === undefined ? { error: p.message } : p.result),
        ];

      case "usage.updated":
        return [custom(CUSTOM.usage, p.usage)];

      case "context.updated":
      case "runtime.updated":
        return [];

      case "run.unsaved":
        return [
          ...this.closeText(),
          custom(CUSTOM.final, {
            outcome: "failed",
            parts: p.parts,
            error: { code: "database", message: p.message, retryable: false },
          }),
          { type: "RUN_ERROR", code: "database", message: p.message },
        ];

      case "run.completed":
        return [
          ...this.closeText(),
          custom(CUSTOM.final, {
            outcome: "completed",
            parts: p.parts,
            title: p.title,
            finishReason: p.finishReason,
          }),
          { type: "RUN_FINISHED", threadId: this.threadId, runId: this.runId },
        ];

      case "run.cancelled":
        return [
          ...this.closeText(),
          custom(CUSTOM.final, { outcome: "cancelled", parts: p.parts }),
          { type: "RUN_FINISHED", threadId: this.threadId, runId: this.runId },
        ];

      case "run.failed":
        return [
          ...this.closeText(),
          custom(CUSTOM.final, {
            outcome: "failed",
            parts: p.parts,
            error: { code: p.code, message: p.message, retryable: p.retryable },
          }),
          { type: "RUN_ERROR", message: p.message, code: p.code },
        ];
    }
  }

  private closeText(): BaseEvent[] {
    if (this.openText === null) return [];
    const messageId = this.openText;
    this.openText = null;
    return [{ type: "TEXT_MESSAGE_END", messageId }];
  }

  private toolResult(toolCallId: string, result: unknown): BaseEvent {
    return {
      type: "TOOL_CALL_RESULT",
      messageId: `${this.runId}:result:${toolCallId}`,
      toolCallId,
      content: JSON.stringify(result ?? null),
      role: "tool",
    };
  }
}
