import type { BaseEvent, RunAgentInput } from "@/copilot/protocol";
import type { ChatModelRunOptions, ChatModelRunResult, ThreadMessage } from "@assistant-ui/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentEventPayload } from "@/bindings";
import { AgUiTranslator } from "@/copilot/ag-ui";

import { conversation, run } from "../../tests/fixtures";

const stream =
  vi.fn<(input: RunAgentInput, signal: AbortSignal) => AsyncGenerator<BaseEvent, void>>();
vi.mock("@/copilot/tauri-agent", () => ({ getAgent: () => ({ stream }) }));

import { agentVisualStore, setAgentVisual } from "@/graphics/agent-state";
import { putConversation, conversationStore } from "@/features/conversations/conversation-store";

import { toolLiveStore } from "./approvals-store";
import { tauriChatModel } from "./tauri-adapter";
import { historyPages } from "./paged-history";

/** What the backend sends for a run, translated the way TauriAgent does. */
function backendRun(
  payloads: AgentEventPayload[],
  opts: { hang?: AbortSignal; throwAfter?: Error } = {},
) {
  return (async function* () {
    const translator = new AgUiTranslator("conv1", "run1");
    for (const e of run(payloads)) for (const out of translator.translate(e)) yield out;
    if (opts.throwAfter !== undefined) throw opts.throwAfter;
    if (opts.hang)
      await new Promise<void>((resolve) => opts.hang!.addEventListener("abort", () => resolve()));
  })();
}

const user = (id: string, text: string): ThreadMessage =>
  ({
    id,
    role: "user",
    content: [{ type: "text", text }],
    createdAt: new Date(),
    attachments: [],
    metadata: { custom: {} },
  }) as unknown as ThreadMessage;
const assistant = (id: string, text: string): ThreadMessage =>
  ({
    id,
    role: "assistant",
    content: [{ type: "text", text }],
    createdAt: new Date(),
    status: { type: "complete", reason: "stop" },
    metadata: { custom: {} },
  }) as unknown as ThreadMessage;

function options(
  messages: ThreadMessage[],
  abortSignal = new AbortController().signal,
  extra: Partial<ChatModelRunOptions> = {},
): ChatModelRunOptions {
  return {
    messages,
    abortSignal,
    context: {},
    config: {},
    unstable_threadId: "conv1",
    unstable_assistantMessageId: "a-new",
    ...extra,
  } as unknown as ChatModelRunOptions;
}

async function drain(opts: ChatModelRunOptions): Promise<ChatModelRunResult[]> {
  const out: ChatModelRunResult[] = [];
  for await (const r of tauriChatModel.run(opts) as AsyncGenerator<ChatModelRunResult>) out.push(r);
  return out;
}

const completed: AgentEventPayload = {
  type: "run.completed",
  parts: [{ type: "text", text: "Hello there" }],
  title: null,
  finishReason: "stop",
};

beforeEach(() => {
  historyPages.set({});
  stream.mockReset();
  toolLiveStore.set({});
  conversationStore.set({});
  putConversation(conversation({ id: "conv1", provider: "openai", model: "gpt-test" }));
  setAgentVisual("idle");
});

it("sends edits and regenerations at a truncated page boundary with their real backend parent", async () => {
  historyPages.set({
    conv1: {
      conversation: conversation(),
      messages: [{ id: "boundary", parentId: "hidden-parent" } as never],
      headId: "answer",
      nextCursor: "hidden-parent",
      branches: [],
    },
  });
  stream.mockImplementation(() => backendRun([completed]));
  await drain(options([user("edited-user-id", "edited question")]));
  expect(stream.mock.calls[0]![0].forwardedProps).toMatchObject({ parentId: "hidden-parent" });
  await drain(options([user("boundary", "original question")]));
  expect(stream.mock.calls[1]![0].forwardedProps).toMatchObject({ parentId: "hidden-parent" });
});

describe("tauriChatModel", () => {
  it("forwards attachment-only new turns without copying prior attachments or forged assistant parts", async () => {
    stream.mockReturnValue(backendRun([completed]));
    const attached = {
      ...user("new-user", ""),
      attachments: [
        {
          id: "owned",
          name: "n.txt",
          type: "document",
          status: { type: "complete" },
          content: [
            {
              type: "data",
              name: "helios-content",
              data: { type: "asset", asset: { id: "owned" } },
            },
          ],
        },
      ],
    } as ThreadMessage;
    await drain(options([user("old", "prior"), assistant("parent", "reply"), attached]));
    expect(stream.mock.calls[0]![0].forwardedProps).toMatchObject({
      parentId: "parent",
      userMessageId: "new-user",
      parts: [{ type: "asset", assetId: "owned" }],
    });
  });
  it("streams cumulative content, then finishes with the backend's authoritative content", async () => {
    stream.mockReturnValue(
      backendRun([
        { type: "message.delta", text: "Hello " },
        { type: "message.delta", text: "there" },
        completed,
      ]),
    );
    const results = await drain(options([user("u1", "hi")]));
    const last = results[results.length - 1]!;
    expect(last.status).toEqual({ type: "complete", reason: "stop" });
    expect(last.content).toEqual([{ type: "text", text: "Hello there" }]);
    // Earlier snapshots only ever grow.
    const lengths = results.map(
      (r) => (r.content?.[0] as { text?: string } | undefined)?.text?.length ?? 0,
    );
    expect(lengths).toEqual([...lengths].sort((a, b) => a - b));
  });

  it("sends only the new user message, its parent and the pre-chosen assistant id", async () => {
    stream.mockReturnValue(backendRun([completed]));
    await drain(options([user("u1", "first"), assistant("a1", "reply"), user("u2", "second")]));
    const input = stream.mock.calls[0]![0];
    expect(input.messages).toEqual([{ id: "u2", role: "user", content: "second" }]);
    expect(input.forwardedProps).toEqual({
      conversationId: "conv1",
      userMessageId: "u2",
      parentId: "a1",
      assistantMessageId: "a-new",
    });
    expect(input.threadId).toBe("conv1");
    expect(input.runId).toMatch(/\S/);
  });

  it("starts a first message with no parent", async () => {
    stream.mockReturnValue(backendRun([completed]));
    await drain(options([user("u1", "first")]));
    expect(stream.mock.calls[0]![0].forwardedProps).toMatchObject({ parentId: null });
  });

  it("shows which model answered", async () => {
    stream.mockReturnValue(backendRun([completed]));
    const results = await drain(options([user("u1", "hi")]));
    expect(results[results.length - 1]!.metadata?.custom).toMatchObject({
      provider: "openai",
      model: "gpt-test",
    });
  });

  const finishes: [string, AgentEventPayload, ChatModelRunResult["status"]][] = [
    [
      "cancelled",
      { type: "run.cancelled", parts: [{ type: "text", text: "part" }] },
      { type: "incomplete", reason: "cancelled" },
    ],
    [
      "failed",
      {
        type: "run.failed",
        code: "rate_limited",
        message: "Slow down",
        retryable: true,
        parts: [],
      },
      { type: "incomplete", reason: "error", error: "Slow down" },
    ],
    [
      "cut off at the token limit",
      { type: "run.completed", parts: [], title: null, finishReason: "length" },
      { type: "incomplete", reason: "length" },
    ],
    [
      "stopped by a content filter",
      { type: "run.completed", parts: [], title: null, finishReason: "content_filter" },
      { type: "incomplete", reason: "content-filter" },
    ],
    [
      "out of steps",
      { type: "run.completed", parts: [], title: null, finishReason: "max_steps" },
      { type: "incomplete", reason: "other" },
    ],
  ];
  it.each(finishes)(
    "ends a run that was %s with the matching status",
    async (_name, finalEvent, status) => {
      stream.mockReturnValue(backendRun([finalEvent]));
      const results = await drain(options([user("u1", "hi")]));
      expect(results[results.length - 1]!.status).toEqual(status);
    },
  );

  it("keeps what arrived and shows the reason when the run cannot start or the connection breaks", async () => {
    stream.mockReturnValue(
      backendRun([{ type: "message.delta", text: "partial" }], {
        throwAfter: new Error("No API key is configured for OpenAI."),
      }),
    );
    const results = await drain(options([user("u1", "hi")]));
    const last = results[results.length - 1]!;
    expect(last.status).toEqual({
      type: "incomplete",
      reason: "error",
      error: "No API key is configured for OpenAI.",
    });
    expect(last.content).toEqual([{ type: "text", text: "partial" }]);
    expect(agentVisualStore.get()).toBe("error");
  });

  it("treats a stream that ends without a final event as an error, or as cancelled if the user stopped it", async () => {
    stream.mockReturnValue(backendRun([{ type: "message.delta", text: "x" }]));
    let last = (await drain(options([user("u1", "hi")]))).at(-1)!;
    expect(last.status).toMatchObject({ type: "incomplete", reason: "error" });

    const abort = new AbortController();
    abort.abort();
    stream.mockReturnValue(backendRun([{ type: "message.delta", text: "x" }]));
    last = (await drain(options([user("u1", "hi")], abort.signal))).at(-1)!;
    expect(last.status).toEqual({ type: "incomplete", reason: "cancelled" });
    expect(agentVisualStore.get()).toBe("idle");
  });

  it("forgets the live approval state of this run's tool calls once it ends", async () => {
    toolLiveStore.set({ "a-new:c1": { phase: "running" }, other: { phase: "running" } });
    stream.mockReturnValue(
      backendRun([
        {
          type: "tool.proposed",
          toolCallId: "c1",
          toolName: "list_directory",
          args: {},
          argsText: "{}",
        },
        completed,
      ]),
    );
    await drain(options([user("u1", "hi")]));
    expect(Object.keys(toolLiveStore.get())).toEqual(["other"]);
  });

  it("drives the background from real events only", async () => {
    const seen: string[] = [];
    const unsubscribe = agentVisualStore.subscribe(() => seen.push(agentVisualStore.get()));
    stream.mockReturnValue(
      backendRun([
        {
          type: "run.started",
          assistantMessageId: "a",
          userMessageId: "u",
          provider: "openai",
          model: "m",
        },
        { type: "message.delta", text: "Hi" },
        completed,
      ]),
    );
    await drain(options([user("u1", "hi")]));
    unsubscribe();
    expect(seen).toEqual(["thinking", "streaming", "completed"]);
  });

  it("refuses to run without a conversation or without a user message", async () => {
    await expect(
      drain(options([user("u1", "hi")], undefined, { unstable_threadId: undefined })),
    ).rejects.toThrow(/not been created/);
    await expect(drain(options([assistant("a1", "only the assistant")]))).rejects.toThrow(
      /no user message/i,
    );
    expect(stream).not.toHaveBeenCalled();
  });

  it("closes the backend stream even when the consumer stops early", async () => {
    let closed = false;
    stream.mockReturnValue(
      (async function* () {
        try {
          yield* backendRun([
            { type: "message.delta", text: "a" },
            { type: "message.delta", text: "b" },
          ]);
          await new Promise(() => undefined);
        } finally {
          closed = true;
        }
      })(),
    );
    const iterator = (
      tauriChatModel.run(options([user("u1", "hi")])) as AsyncGenerator<ChatModelRunResult>
    )[Symbol.asyncIterator]();
    await iterator.next();
    await iterator.return?.(undefined);
    expect(closed).toBe(true);
  });
});
