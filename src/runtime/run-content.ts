import type { BaseEvent } from "@/copilot/protocol";

import type { MessagePart, Usage } from "@/bindings";
import {
  CUSTOM,
  type ApprovalRequiredValue,
  type CustomPayloads,
  type FinalValue,
  type ToolFailedValue,
} from "@/copilot/ag-ui";

type TextPart = { type: "text"; text: string };
export type ToolPart = {
  type: "tool-call";
  toolCallId: string;
  toolName: string;
  args: Record<string, never>;
  argsText: string;
  result?: unknown;
  isError?: boolean;
};
type DurablePart = {
  type: "data";
  name: "helios-content";
  data: Exclude<MessagePart, { type: "text" | "tool-call" }>;
};
export type ContentPart = TextPart | ToolPart | DurablePart;

interface Loose {
  type: string;
  messageId?: string;
  delta?: string;
  toolCallId?: string;
  toolCallName?: string;
  content?: string;
  name?: string;
  value?: unknown;
}

/** Side effects of an event that are not message content (approvals, status, usage). */
export interface RunSideEffects {
  onApproval?(approval: ApprovalRequiredValue): void;
  onToolStarted?(toolCallId: string): void;
  onToolFailed?(failure: ToolFailedValue): void;
}

export function fromBackendParts(parts: readonly MessagePart[]): ContentPart[] {
  return parts.map((part): ContentPart => {
    if (part.type === "text") return { type: "text", text: part.text };
    if (part.type !== "tool-call") return { type: "data", name: "helios-content", data: part };
    return {
      type: "tool-call",
      toolCallId: part.toolCallId,
      toolName: part.toolName,
      args: part.args as Record<string, never>,
      argsText: part.argsText,
      ...(part.result !== undefined && part.result !== null ? { result: part.result } : {}),
      ...(part.isError ? { isError: true } : {}),
    };
  });
}

function parseJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

/**
 * Folds AG-UI events into assistant-ui message content.
 *
 * assistant-ui's chat adapters yield the *cumulative* content so far rather than deltas, so this
 * keeps the full part list and hands out a fresh array per snapshot. Parts that did not change keep
 * their identity, which lets React skip re-rendering them while the tail streams.
 */
export class RunContent {
  private parts: ContentPart[] = [];
  private textIndex = new Map<string, number>();
  private toolIndex = new Map<string, number>();
  private failed = new Set<string>();

  usage: Usage | undefined;
  final: FinalValue | undefined;

  constructor(private readonly effects: RunSideEffects = {}) {}

  /** Returns true when the visible content changed. */
  apply(event: BaseEvent): boolean {
    const e = event as unknown as Loose;
    switch (e.type) {
      case "TEXT_MESSAGE_START": {
        if (e.messageId === undefined) return false;
        this.textIndex.set(e.messageId, this.parts.length);
        this.parts.push({ type: "text", text: "" });
        return false;
      }
      case "TEXT_MESSAGE_CONTENT": {
        const index = e.messageId === undefined ? undefined : this.textIndex.get(e.messageId);
        if (index === undefined || !e.delta) return false;
        const part = this.parts[index];
        if (part?.type !== "text") return false;
        this.parts[index] = { type: "text", text: part.text + e.delta };
        return true;
      }
      case "TOOL_CALL_START": {
        if (e.toolCallId === undefined || e.toolCallName === undefined) return false;
        this.toolIndex.set(e.toolCallId, this.parts.length);
        this.parts.push({
          type: "tool-call",
          toolCallId: e.toolCallId,
          toolName: e.toolCallName,
          args: {},
          argsText: "",
        });
        return true;
      }
      case "TOOL_CALL_ARGS": {
        const part = this.tool(e.toolCallId);
        if (!part || e.delta === undefined) return false;
        const argsText = part.argsText + e.delta;
        const parsed = parseJson(argsText);
        this.replaceTool(part, {
          argsText,
          args: (typeof parsed === "object" && parsed !== null ? parsed : {}) as Record<
            string,
            never
          >,
        });
        return true;
      }
      case "TOOL_CALL_RESULT": {
        const part = this.tool(e.toolCallId);
        if (!part) return false;
        this.replaceTool(part, {
          result: e.content === undefined ? null : parseJson(e.content),
          ...(this.failed.has(part.toolCallId) ? { isError: true } : {}),
        });
        return true;
      }
      case "CUSTOM":
        return this.custom(e.name, e.value);
      default:
        return false;
    }
  }

  snapshot(): ContentPart[] {
    return this.parts.slice();
  }

  /** Backend-authoritative content, used once the run ends so nothing is lost or duplicated. */
  reconciled(): ContentPart[] {
    return this.final ? fromBackendParts(this.final.parts) : this.snapshot();
  }

  toolCallIds(): string[] {
    return [...this.toolIndex.keys()];
  }

  private custom(name: string | undefined, value: unknown): boolean {
    switch (name) {
      case CUSTOM.approvalRequired:
        this.effects.onApproval?.(value as CustomPayloads[typeof CUSTOM.approvalRequired]);
        return false;
      case CUSTOM.toolStarted:
        this.effects.onToolStarted?.(
          (value as CustomPayloads[typeof CUSTOM.toolStarted]).toolCallId,
        );
        return false;
      case CUSTOM.toolFailed: {
        const failure = value as ToolFailedValue;
        this.failed.add(failure.toolCallId);
        this.effects.onToolFailed?.(failure);
        return false;
      }
      case CUSTOM.usage:
        this.usage = value as Usage;
        return false;
      case CUSTOM.final:
        this.final = value as FinalValue;
        return false;
      default:
        return false;
    }
  }

  private tool(id: string | undefined): ToolPart | undefined {
    const index = id === undefined ? undefined : this.toolIndex.get(id);
    const part = index === undefined ? undefined : this.parts[index];
    return part?.type === "tool-call" ? part : undefined;
  }

  private replaceTool(part: ToolPart, change: Partial<ToolPart>): void {
    const index = this.toolIndex.get(part.toolCallId);
    if (index !== undefined) this.parts[index] = { ...part, ...change };
  }
}
