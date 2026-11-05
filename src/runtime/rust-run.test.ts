import { beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentEvent, StartRunRequest } from "@/bindings";

import { event } from "../../tests/fixtures";

const h = vi.hoisted(() => {
  class FakeChannel {
    onmessage: (event: unknown) => void = () => undefined;
    emit(e: unknown) {
      this.onmessage(e);
    }
  }
  return { channels: [] as FakeChannel[], FakeChannel };
});

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class extends h.FakeChannel {
    constructor() {
      super();
      h.channels.push(this);
    }
  },
}));

const startRun = vi.fn();
const cancelRun = vi.fn();
vi.mock("@/lib/tauri", () => ({
  api: {
    startRun: (...a: unknown[]) => startRun(...a),
    cancelRun: (...a: unknown[]) => cancelRun(...a),
  },
}));

import { CANCEL_GRACE_MS, isTerminal, streamRun } from "./rust-run";
import { forgetTemporaryChat } from "./temporary-lifecycle";

const request: StartRunRequest = {
  runId: "run1",
  conversationId: "conv1",
  userMessage: { id: "u1", parentId: null, text: "hi" },
  assistantMessageId: "a1",
};

const started = (seq: number) =>
  event(
    {
      type: "run.started",
      assistantMessageId: "a1",
      userMessageId: "u1",
      provider: "openai",
      model: "m",
    },
    seq,
  );
const delta = (seq: number, text: string) => event({ type: "message.delta", text }, seq);
const completed = (seq: number) =>
  event({ type: "run.completed", parts: [], title: null, finishReason: "stop" }, seq);

const channel = () => h.channels[h.channels.length - 1]!;
const tick = () => new Promise((r) => setTimeout(r, 0));
it("drops queued temporary text and late events when the chat closes", async () => {
  const temporary = { ...request, conversationId: "temporary-stream-close" };
  const stream = streamRun(temporary);
  const first = stream.next();
  await tick();
  channel().emit({ ...started(0), conversationId: temporary.conversationId });
  await first;
  channel().emit({ ...delta(1, "private queued text"), conversationId: temporary.conversationId });
  forgetTemporaryChat(temporary.conversationId);
  expect((await stream.next()).done).toBe(true);
  channel().emit({ ...delta(2, "late private text"), conversationId: temporary.conversationId });
  expect((await stream.next()).done).toBe(true);
});

beforeEach(() => {
  h.channels.length = 0;
  startRun.mockReset().mockResolvedValue(undefined);
  cancelRun.mockReset().mockResolvedValue(undefined);
});

describe("streamRun", () => {
  it("ends on an unsaved terminal answer and retains its content", async () => {
    const seen: AgentEvent[] = [];
    const consume = (async () => {
      for await (const e of streamRun(request)) seen.push(e);
    })();
    await tick();
    channel().emit(
      event(
        {
          type: "run.unsaved",
          message: "Answer not saved",
          parts: [{ type: "text", text: "keep me" }],
        },
        0,
      ),
    );
    await consume;
    expect(seen).toHaveLength(1);
    expect(seen[0]?.payload).toMatchObject({
      type: "run.unsaved",
      parts: [{ type: "text", text: "keep me" }],
    });
    expect(cancelRun).not.toHaveBeenCalled();
  });
  it("delivers events in order and ends after the terminal one, without cancelling", async () => {
    const seen: AgentEvent[] = [];
    const consume = (async () => {
      for await (const e of streamRun(request)) seen.push(e);
    })();
    await tick();
    expect(startRun).toHaveBeenCalledWith(request, channel());

    channel().emit(started(0));
    channel().emit(delta(1, "Hel"));
    channel().emit(delta(2, "lo"));
    channel().emit(completed(3));
    await consume;

    expect(seen.map((e) => e.seq)).toEqual([0, 1, 2, 3]);
    expect(cancelRun).not.toHaveBeenCalled();
  });

  it("queues events that arrive before the consumer is waiting, so a slow consumer loses nothing", async () => {
    const iterator = streamRun(request);
    const first = iterator.next();
    await tick();
    for (let i = 0; i < 50; i++) channel().emit(delta(i, String(i)));
    channel().emit(completed(50));

    const seen: number[] = [];
    let step = await first;
    while (!step.done) {
      seen.push(step.value.seq);
      await tick(); // slow consumer
      step = await iterator.next();
    }
    expect(seen).toHaveLength(51);
    expect(seen).toEqual([...seen].sort((a, b) => a - b));
  });

  it("cancels by run id as soon as the signal aborts, even while start_run is still pending", async () => {
    startRun.mockReturnValue(new Promise(() => undefined)); // never returns
    const abort = new AbortController();
    const iterator = streamRun(request, abort.signal);
    const pending = iterator.next();
    await tick();

    abort.abort();
    expect(cancelRun).toHaveBeenCalledWith("run1");

    // The backend confirms with a terminal event, which ends the stream.
    channel().emit(event({ type: "run.cancelled", parts: [] }, 1));
    await expect(pending).resolves.toMatchObject({ value: { payload: { type: "run.cancelled" } } });
  });

  it("cancels immediately when the signal is already aborted", async () => {
    const abort = new AbortController();
    abort.abort();
    const iterator = streamRun(request, abort.signal);
    const pending = iterator.next();
    await tick();
    expect(cancelRun).toHaveBeenCalledWith("run1");
    channel().emit(event({ type: "run.cancelled", parts: [] }, 0));
    await expect(pending).resolves.toMatchObject({ value: { payload: { type: "run.cancelled" } } });
    expect(cancelRun).toHaveBeenCalledTimes(1);
  });

  it("gives up waiting after Stop if the backend never confirms, so the UI is never left hanging", async () => {
    vi.useFakeTimers();
    const abort = new AbortController();
    const seen: AgentEvent[] = [];
    const consume = (async () => {
      for await (const e of streamRun(request, abort.signal)) seen.push(e);
    })();
    await vi.advanceTimersByTimeAsync(0);
    channel().emit(started(0));
    await vi.advanceTimersByTimeAsync(0);

    abort.abort();
    expect(cancelRun).toHaveBeenCalledWith("run1");
    await vi.advanceTimersByTimeAsync(CANCEL_GRACE_MS - 1);
    let finished = false;
    void consume.then(() => (finished = true));
    await vi.advanceTimersByTimeAsync(0);
    expect(finished).toBe(false);

    await vi.advanceTimersByTimeAsync(2);
    await consume;
    expect(seen.map((e) => e.seq)).toEqual([0]);
  });

  it("cancels the run when the consumer stops early, so no provider stream is orphaned", async () => {
    const iterator = streamRun(request);
    const first = iterator.next();
    await tick();
    channel().emit(started(0));
    await first;

    await iterator.return(undefined);
    expect(cancelRun).toHaveBeenCalledTimes(1);
    expect(cancelRun).toHaveBeenCalledWith("run1");
  });

  it("drops events that arrive after the stream has been closed", async () => {
    const iterator = streamRun(request);
    const first = iterator.next();
    await tick();
    const ch = channel();
    ch.emit(started(0));
    await first;
    await iterator.return(undefined);

    expect(() => ch.emit(delta(1, "late"))).not.toThrow();
    await expect(iterator.next()).resolves.toMatchObject({ done: true });
  });

  it("surfaces a run that could not start", async () => {
    startRun.mockRejectedValue(new Error("No API key is configured for OpenAI."));
    await expect(
      (async () => {
        for await (const _ of streamRun(request)) void _;
      })(),
    ).rejects.toThrow("No API key");
  });

  it("recognises the three terminal event types", () => {
    expect(isTerminal(completed(0))).toBe(true);
    expect(isTerminal(event({ type: "run.cancelled", parts: [] }))).toBe(true);
    expect(
      isTerminal(
        event({ type: "run.failed", code: "network", message: "x", retryable: true, parts: [] }),
      ),
    ).toBe(true);
    expect(isTerminal(delta(0, "x"))).toBe(false);
    expect(isTerminal(started(0))).toBe(false);
  });
});
