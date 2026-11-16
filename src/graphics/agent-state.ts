import type { BaseEvent } from "@/copilot/protocol";

import { CUSTOM, type FinalValue } from "@/copilot/ag-ui";
import { toolKind } from "@/components/chat/tool-labels";
import { Store, useStore } from "@/lib/store";

import type { AgentVisualState, VisualActivity } from "./protocol";

/**
 * What the assistant is doing, for the graphics layer. It is set only from real agent events:
 * the background never shows "thinking" that the backend did not report.
 */
export const agentVisualStore = new Store<AgentVisualState>("idle");

/**
 * The kind of tool running right now, for tool-specific background effects. Like the state, it
 * comes only from real tool-call events, and it is shown only while the state is "tool".
 */
export const agentActivityStore = new Store<VisualActivity>("none");

/** Tool calls in flight and what each one looks like, so a later id-only event can resolve it. */
const runningCalls = new Map<string, VisualActivity>();

let settleTimer: number | undefined;

export function setAgentVisual(state: AgentVisualState, revertToIdleMs?: number): void {
  window.clearTimeout(settleTimer);
  agentVisualStore.set(state);
  // Nothing runs once a run is over: forget its calls so the next run starts clean.
  if (state === "idle" || state === "error" || state === "completed") clearActivity();
  if (revertToIdleMs !== undefined) {
    settleTimer = window.setTimeout(() => agentVisualStore.set("idle"), revertToIdleMs);
  }
}

function clearActivity(): void {
  runningCalls.clear();
  agentActivityStore.set("none");
}

export function useAgentVisual(): AgentVisualState {
  return useStore(agentVisualStore);
}

/** The activity to draw: the running tool's kind while a tool runs, otherwise "none". */
export function useAgentActivity(): VisualActivity {
  const state = useAgentVisual();
  const activity = useStore(agentActivityStore);
  return state === "tool" ? activity : "none";
}

/** Which background effect a tool gets. Tools with no distinct look get none. */
export function activityForTool(name: string): VisualActivity {
  switch (toolKind(name)) {
    case "web":
      return "web";
    case "read":
    case "folder":
    case "knowledge":
      return "scan";
    case "command":
    case "analysis":
      return "compute";
    case "image":
      return "image";
    default:
      return "none";
  }
}

interface Loose {
  type: string;
  name?: string;
  value?: unknown;
  toolCallId?: string;
  toolCallName?: string;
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

/** Track which tool calls are running, and what the most recent one looks like. */
function trackActivity(event: BaseEvent): void {
  const e = event as unknown as Loose;
  if (e.type === "RUN_STARTED") {
    clearActivity();
    return;
  }
  if (e.type === "TOOL_CALL_START" && e.toolCallId && e.toolCallName) {
    const activity = activityForTool(e.toolCallName);
    runningCalls.set(e.toolCallId, activity);
    agentActivityStore.set(activity);
    return;
  }
  if (e.type === "CUSTOM" && e.name === CUSTOM.toolStarted) {
    const id = (e.value as { toolCallId?: string } | undefined)?.toolCallId;
    const activity = id ? runningCalls.get(id) : undefined;
    if (activity) agentActivityStore.set(activity);
    return;
  }
  if (e.type === "TOOL_CALL_RESULT" && e.toolCallId) {
    runningCalls.delete(e.toolCallId);
    // Another call may still be going (parallel tools): show the latest one that is.
    const remaining = [...runningCalls.values()];
    agentActivityStore.set(remaining.at(-1) ?? "none");
  }
}

export function applyVisualEvent(event: BaseEvent): void {
  trackActivity(event);
  const next = visualFor(event);
  if (next) setAgentVisual(next.state, next.revertMs);
}
