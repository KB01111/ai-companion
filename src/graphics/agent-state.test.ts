import type { BaseEvent } from "@/copilot/protocol";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { CUSTOM } from "@/copilot/ag-ui";

import {
  activityForTool,
  agentActivityStore,
  agentVisualStore,
  applyVisualEvent,
  setAgentVisual,
  visualFor,
} from "./agent-state";

const ev = (e: object) => e as unknown as BaseEvent;
const custom = (name: string, value: unknown = {}) => ev({ type: "CUSTOM", name, value });

describe("visualFor (the background only reflects real events)", () => {
  it("maps run progress to states", () => {
    expect(visualFor(ev({ type: "RUN_STARTED" }))).toEqual({ state: "thinking" });
    expect(visualFor(ev({ type: "TEXT_MESSAGE_START" }))).toEqual({ state: "streaming" });
    expect(visualFor(ev({ type: "TEXT_MESSAGE_CONTENT" }))).toEqual({ state: "streaming" });
    expect(visualFor(ev({ type: "TOOL_CALL_START" }))).toEqual({ state: "tool" });
    expect(visualFor(ev({ type: "TOOL_CALL_RESULT" }))).toEqual({ state: "thinking" });
  });

  it("shows a pending approval as its own calm state", () => {
    expect(visualFor(custom(CUSTOM.approvalRequired))).toEqual({ state: "awaiting-approval" });
    expect(visualFor(custom(CUSTOM.toolStarted))).toEqual({ state: "tool" });
  });

  it("flashes completion briefly, and settles quietly on cancellation", () => {
    expect(visualFor(custom(CUSTOM.final, { outcome: "completed" }))).toEqual({
      state: "completed",
      revertMs: 1400,
    });
    expect(visualFor(custom(CUSTOM.final, { outcome: "cancelled" }))).toEqual({ state: "idle" });
  });

  it("shows an error, then recovers", () => {
    expect(visualFor(ev({ type: "RUN_ERROR" }))).toEqual({ state: "error", revertMs: 6000 });
  });

  it("has no opinion about events that say nothing about activity", () => {
    expect(visualFor(ev({ type: "TEXT_MESSAGE_END" }))).toBeNull();
    expect(visualFor(ev({ type: "RUN_FINISHED" }))).toBeNull();
    expect(visualFor(custom(CUSTOM.usage))).toBeNull();
    expect(visualFor(custom(CUSTOM.final, { outcome: "failed" }))).toBeNull();
    expect(visualFor(custom("something.else"))).toBeNull();
  });
});

describe("applyVisualEvent", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    setAgentVisual("idle");
  });
  afterEach(() => vi.useRealTimers());

  it("returns to idle after a timed state, and not before", () => {
    applyVisualEvent(custom(CUSTOM.final, { outcome: "completed" }));
    expect(agentVisualStore.get()).toBe("completed");
    vi.advanceTimersByTime(1399);
    expect(agentVisualStore.get()).toBe("completed");
    vi.advanceTimersByTime(2);
    expect(agentVisualStore.get()).toBe("idle");
  });

  it("a new run cancels a pending return to idle", () => {
    applyVisualEvent(ev({ type: "RUN_ERROR" }));
    vi.advanceTimersByTime(3000);
    applyVisualEvent(ev({ type: "RUN_STARTED" }));
    vi.advanceTimersByTime(10_000);
    expect(agentVisualStore.get()).toBe("thinking");
  });

  it("leaves the state alone for events it does not map", () => {
    setAgentVisual("streaming");
    applyVisualEvent(ev({ type: "TEXT_MESSAGE_END" }));
    expect(agentVisualStore.get()).toBe("streaming");
  });
});

describe("tool activity (the background effect follows the running tool)", () => {
  const start = (id: string, name: string) =>
    applyVisualEvent(ev({ type: "TOOL_CALL_START", toolCallId: id, toolCallName: name }));
  const result = (id: string) =>
    applyVisualEvent(ev({ type: "TOOL_CALL_RESULT", toolCallId: id, content: "" }));

  beforeEach(() => {
    vi.useFakeTimers();
    setAgentVisual("idle");
  });
  afterEach(() => vi.useRealTimers());

  it("maps tool kinds to effects, and gives unrecognised tools none", () => {
    expect(activityForTool("tavily_search")).toBe("web");
    expect(activityForTool("tavily_extract")).toBe("web");
    expect(activityForTool("read_text_file")).toBe("scan");
    expect(activityForTool("list_directory")).toBe("scan");
    expect(activityForTool("search_knowledge_base")).toBe("scan");
    expect(activityForTool("run_sandboxed_command")).toBe("compute");
    expect(activityForTool("run_python_analysis")).toBe("compute");
    expect(activityForTool("generate_image")).toBe("image");
    expect(activityForTool("write_text_file")).toBe("none");
    expect(activityForTool("server__some_tool")).toBe("none");
  });

  it("follows a call from start to result", () => {
    applyVisualEvent(ev({ type: "RUN_STARTED" }));
    start("a", "tavily_search");
    expect(agentActivityStore.get()).toBe("web");
    result("a");
    expect(agentActivityStore.get()).toBe("none");
  });

  it("resolves an id-only start event from the call it announced", () => {
    start("a", "run_shell");
    applyVisualEvent(ev({ type: "TOOL_CALL_START", toolCallId: "b", toolCallName: "read_file" }));
    applyVisualEvent(custom(CUSTOM.toolStarted, { toolCallId: "a" }));
    expect(agentActivityStore.get()).toBe("compute");
  });

  it("keeps showing a call that is still running when a parallel one finishes", () => {
    start("a", "tavily_search");
    start("b", "generate_image");
    result("b");
    expect(agentActivityStore.get()).toBe("web");
  });

  it("clears when the run ends, fails or is cancelled", () => {
    start("a", "tavily_search");
    applyVisualEvent(custom(CUSTOM.final, { outcome: "completed" }));
    expect(agentActivityStore.get()).toBe("none");
    start("b", "tavily_search");
    applyVisualEvent(ev({ type: "RUN_ERROR" }));
    expect(agentActivityStore.get()).toBe("none");
    start("c", "tavily_search");
    setAgentVisual("idle");
    expect(agentActivityStore.get()).toBe("none");
  });
});
