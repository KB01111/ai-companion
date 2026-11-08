import { describe, expect, it, vi } from "vitest";
import type { ActiveRunSnapshot, AgentObservation } from "@/bindings";
import { RunAttachment } from "./run-observation";

const snapshot = (lastSeq = 1, text = "a"): ActiveRunSnapshot => ({
  runId: "r",
  conversationId: "c",
  ownerWindow: "companion",
  assistantMessageId: "a",
  userMessageId: "u",
  provider: "openai",
  model: "model",
  lastSeq,
  parts: [{ type: "text", text }],
  approvals: [],
  context: null,
  runtime: null,
  usage: null,
  terminal: null,
});
const delta = (seq: number, text: string): AgentObservation => ({
  ownerWindow: "companion",
  event: {
    v: 1,
    runId: "r",
    conversationId: "c",
    at: 0,
    seq,
    payload: { type: "message.delta", text },
  },
});

describe("passive run attachment", () => {
  it("retains runtime and subagent progress without replacing message content", async () => {
    let listener!: (event: AgentObservation) => void;
    const publish = vi.fn();
    const attachment = new RunAttachment(async () => snapshot(), publish);
    await attachment.start(async (receive) => {
      listener = receive;
      return () => {};
    });
    const runtime = {
      engine: "prime",
      profileId: "coding",
      phase: "running" as const,
      subagents: [
        {
          id: "child",
          parentId: null,
          name: "Tests",
          status: "running",
          note: "Running tests",
          durationMs: null,
        },
      ],
    };
    listener({
      ...delta(2, ""),
      event: { ...delta(2, "").event, payload: { type: "runtime.updated", runtime } },
    });
    expect(publish).toHaveBeenLastCalledWith({ ...snapshot(), lastSeq: 2, runtime });
    attachment.dispose();
  });
  it("retries a rejected subscription on refresh and coalesces concurrent retries", async () => {
    const unlisten = vi.fn();
    const subscribe = vi
      .fn()
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValue(unlisten);
    const load = vi.fn().mockResolvedValue(snapshot());
    const publish = vi.fn();
    const attachment = new RunAttachment(load, publish);
    await expect(attachment.start(subscribe)).rejects.toThrow("offline");
    expect(load).not.toHaveBeenCalled();
    await Promise.all([attachment.refresh(), attachment.refresh()]);
    expect(subscribe).toHaveBeenCalledTimes(2);
    expect(load).toHaveBeenCalledTimes(1);
    expect(publish).toHaveBeenLastCalledWith(snapshot());
    await attachment.refresh();
    expect(subscribe).toHaveBeenCalledTimes(2);
    expect(load).toHaveBeenCalledTimes(2);
    attachment.dispose();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("cleans up a subscription that completes after disposal without loading", async () => {
    let subscribed!: (unlisten: () => void) => void;
    const unlisten = vi.fn();
    const load = vi.fn();
    const attachment = new RunAttachment(load, vi.fn());
    const ready = attachment.start(
      () =>
        new Promise((resolve) => {
          subscribed = resolve;
        }),
    );
    attachment.dispose();
    subscribed(unlisten);
    await ready;
    await attachment.refresh();
    expect(unlisten).toHaveBeenCalledTimes(1);
    expect(load).not.toHaveBeenCalled();
  });

  it("applies a buffered start to an existing snapshot without losing content", async () => {
    let listener!: (event: AgentObservation) => void;
    const initial = { ...snapshot(), lastSeq: null, provider: null, model: null };
    const publish = vi.fn();
    const attachment = new RunAttachment(async () => initial, publish);
    await attachment.start(async (cb) => {
      listener = cb;
      cb({
        ...delta(0, ""),
        event: {
          ...delta(0, "").event,
          payload: {
            type: "run.started",
            assistantMessageId: "a",
            userMessageId: "u",
            provider: "openai",
            model: "model",
          },
        },
      });
      return () => {};
    });
    expect(publish).toHaveBeenLastCalledWith({
      ...initial,
      lastSeq: 0,
      provider: "openai",
      model: "model",
    });
    listener({
      ...delta(0, ""),
      event: {
        ...delta(0, "").event,
        payload: {
          type: "run.started",
          assistantMessageId: "a",
          userMessageId: "u",
          provider: "other",
          model: "stale",
        },
      },
    });
    expect(publish).toHaveBeenCalledTimes(1);
    attachment.dispose();
  });
  it("refetches a gap discovered in the attachment buffer instead of accepting missing deltas", async () => {
    let listener!: (event: AgentObservation) => void;
    let release!: (value: ActiveRunSnapshot) => void;
    const load = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise<ActiveRunSnapshot>((resolve) => {
            release = resolve;
          }),
      )
      .mockResolvedValueOnce(snapshot(4, "abcd"));
    const publish = vi.fn();
    const attachment = new RunAttachment(load, publish);
    const ready = attachment.start(async (cb) => {
      listener = cb;
      return () => {};
    });
    await Promise.resolve();
    listener(delta(4, "d"));
    release(snapshot());
    await ready;
    expect(publish.mock.lastCall?.[0].parts[0].text).toBe("abcd");
    expect(load).toHaveBeenCalledTimes(2);
  });
  it("subscribes before loading, buffers deltas and ignores snapshot duplicates", async () => {
    let listener!: (event: AgentObservation) => void;
    let subscribed!: () => void;
    let release!: (value: ActiveRunSnapshot) => void;
    const load = vi.fn(
      () =>
        new Promise<ActiveRunSnapshot>((resolve) => {
          release = resolve;
        }),
    );
    const publish = vi.fn();
    const attachment = new RunAttachment(load, publish);
    const ready = attachment.start(async (cb) => {
      listener = cb;
      await new Promise<void>((resolve) => {
        subscribed = resolve;
      });
      return () => {};
    });
    await Promise.resolve();
    expect(load).not.toHaveBeenCalled();
    listener(delta(1, "a"));
    subscribed();
    await Promise.resolve();
    await Promise.resolve();
    expect(load).toHaveBeenCalledTimes(1);
    listener(delta(2, "b"));
    release(snapshot());
    await ready;
    expect(publish.mock.lastCall?.[0]).toMatchObject({
      lastSeq: 2,
      parts: [{ type: "text", text: "ab" }],
    });
    listener(delta(2, "b"));
    expect(publish.mock.lastCall?.[0].parts[0].text).toBe("ab");
    attachment.dispose();
  });

  it("refreshes gaps and replaces delta content with authoritative terminal content", async () => {
    let listener!: (event: AgentObservation) => void;
    const load = vi
      .fn()
      .mockResolvedValueOnce(snapshot())
      .mockResolvedValueOnce(snapshot(3, "abc"));
    const publish = vi.fn();
    const attachment = new RunAttachment(load, publish);
    await attachment.start(async (cb) => {
      listener = cb;
      return () => {};
    });
    listener(delta(4, "d"));
    await attachment.settled();
    expect(publish.mock.lastCall?.[0].parts[0].text).toBe("abcd");
    listener({
      ...delta(5, ""),
      event: {
        ...delta(5, "").event,
        payload: { type: "run.cancelled", parts: [{ type: "text", text: "final" }] },
      },
    });
    expect(publish.mock.lastCall?.[0]).toMatchObject({
      terminal: { type: "run.cancelled" },
      parts: [{ type: "text", text: "final" }],
    });
    expect(load).toHaveBeenCalledTimes(2);
  });
});
