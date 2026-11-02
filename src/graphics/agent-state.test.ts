import type { BaseEvent } from "@/copilot/protocol";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { CUSTOM } from "@/copilot/ag-ui";

import { agentVisualStore, applyVisualEvent, setAgentVisual, visualFor } from "./agent-state";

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
