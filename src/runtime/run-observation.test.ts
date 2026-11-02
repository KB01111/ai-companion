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
      return () => {};
    });
    await Promise.resolve();
    listener(delta(1, "a"));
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
