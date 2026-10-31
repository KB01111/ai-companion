import type { BaseEvent } from "@/copilot/protocol";

import { CUSTOM, type FinalValue } from "@/copilot/ag-ui";
import { Store, useStore } from "@/lib/store";

import type { AgentVisualState } from "./protocol";

/**
 * What the assistant is doing, for the graphics layer. It is set only from real agent events:
 * the background never shows "thinking" that the backend did not report.
 */
export const agentVisualStore = new Store<AgentVisualState>("idle");

let settleTimer: number | undefined;

export function setAgentVisual(state: AgentVisualState, revertToIdleMs?: number): void {
  window.clearTimeout(settleTimer);
  agentVisualStore.set(state);
  if (revertToIdleMs !== undefined) {
    settleTimer = window.setTimeout(() => agentVisualStore.set("idle"), revertToIdleMs);
  }
}

export function useAgentVisual(): AgentVisualState {
  return useStore(agentVisualStore);
}

interface Loose {
  type: string;
  name?: string;
  value?: unknown;
}

/** Map one AG-UI event to the visual state it implies (if any). */
export function visualFor(event: BaseEvent): { state: AgentVisualState; revertMs?: number } | null {
  const e = event as unknown as Loose;
  switch (e.type) {
    case "RUN_STARTED":
      return { state: "thinking" };
    case "TEXT_MESSAGE_START":
    case "TEXT_MESSAGE_CONTENT":
      return { state: "streaming" };
    case "TOOL_CALL_START":
      return { state: "tool" };
    case "TOOL_CALL_RESULT":
      // The tool is done; the model is deciding what to say next.
      return { state: "thinking" };
    case "RUN_ERROR":
      return { state: "error", revertMs: 6000 };
    case "CUSTOM":
      if (e.name === CUSTOM.approvalRequired) return { state: "awaiting-approval" };
      if (e.name === CUSTOM.toolStarted) return { state: "tool" };
      if (e.name === CUSTOM.final) {
        const outcome = (e.value as FinalValue).outcome;
        if (outcome === "completed") return { state: "completed", revertMs: 1400 };
        if (outcome === "cancelled") return { state: "idle" };
      }
      return null;
    default:
      return null;
  }
}

export function applyVisualEvent(event: BaseEvent): void {
  const next = visualFor(event);
  if (next) setAgentVisual(next.state, next.revertMs);
}
