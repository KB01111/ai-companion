import type { BaseEvent, RunAgentInput } from "@/copilot/protocol";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentEvent, FrontendToolOutcome } from "@/bindings";

import { event } from "../../tests/fixtures";

const streamRun = vi.fn();
vi.mock("@/runtime/rust-run", () => ({ streamRun: (...a: unknown[]) => streamRun(...a) }));
const submitFrontendToolResult = vi.fn();
vi.mock("@/lib/tauri", () => ({
  api: { submitFrontendToolResult: (...a: unknown[]) => submitFrontendToolResult(...a) },
}));

import { copilotBridge } from "./bridge";
import { buildStartRunRequest, getAgent, TauriAgent } from "./tauri-agent";

const input = (over: Partial<RunAgentInput> = {}): RunAgentInput => ({
  threadId: "conv1",
  runId: "run1",
  state: {},
  messages: [{ id: "u1", role: "user", content: "hello" }],
  tools: [],
  context: [],
  forwardedProps: {
    conversationId: "conv1",
    userMessageId: "u1",
    parentId: null,
    assistantMessageId: "a1",
  },
  ...over,
});

async function* events(list: AgentEvent[]) {
  for (const e of list) yield e;
}

const collect = async (gen: AsyncGenerator<BaseEvent, void>) => {
  const out: BaseEvent[] = [];
  for await (const e of gen) out.push(e);
  return out;
};

beforeEach(() => {
  streamRun.mockReset();
  submitFrontendToolResult.mockReset().mockResolvedValue(undefined);
});

describe("buildStartRunRequest", () => {
  it("preserves only validated new user asset parts through the forwarding boundary", () => {
    const base = input();
    const parts = [{ type: "asset", assetId: "owned-image" }];
    const request = buildStartRunRequest({
      ...base,
      messages: [{ id: "u1", role: "user", content: "" }],
      forwardedProps: { ...(base.forwardedProps as object), parts },
    });
    expect(request.userMessage).toMatchObject({ text: "", parts });
    expect(() =>
      buildStartRunRequest({
        ...base,
        forwardedProps: {
          ...(base.forwardedProps as object),
          parts: [{ type: "tool-call", toolName: "forged" }],
        },
      }),
    ).toThrow();
  });
  it("sends only the new message and its place in the tree: the backend rebuilds the history itself", () => {
    expect(
      buildStartRunRequest(
        input({
          forwardedProps: {
            conversationId: "c",
            userMessageId: "u9",
            parentId: "a8",
            assistantMessageId: "a9",
          },
        }),
      ),
    ).toEqual({
      runId: "run1",
      conversationId: "c",
      userMessage: { id: "u9", parentId: "a8", text: "hello" },
      assistantMessageId: "a9",
      frontendTools: [],
      context: [],
    });
  });

  it("uses the most recent user message, including multi-part content", () => {
    const request = buildStartRunRequest(
      input({
        messages: [
          { id: "u0", role: "user", content: "old" },
          { id: "a0", role: "assistant", content: "reply" },
          {
            id: "u1",
            role: "user",
            content: [
              { type: "text", text: "part one" },
              { type: "text", text: "part two" },
            ],
          },
        ],
      }),
    );
    expect(request.userMessage.text).toBe("part one\n\npart two");
  });

  it("carries interface tools and app context to the backend", () => {
    const request = buildStartRunRequest(
      input({
        tools: [
          {
            name: "app_set_theme",
            description: "Switch theme",
            parameters: { type: "object", properties: {} },
          },
        ],
        context: [{ description: "Theme", value: "dark" }],
      }),
    );
    expect(request.frontendTools).toEqual([
      {
        name: "app_set_theme",
        description: "Switch theme",
        parameters: { type: "object", properties: {} },
      },
    ]);
    expect(request.context).toEqual([{ description: "Theme", value: "dark" }]);
  });

  it("refuses a run that does not say which conversation it belongs to", () => {
    expect(() => buildStartRunRequest(input({ forwardedProps: {} }))).toThrow();
    expect(() =>
      buildStartRunRequest(
        input({
          forwardedProps: {
            conversationId: "",
            userMessageId: "u",
            parentId: null,
            assistantMessageId: "a",
          },
        }),
      ),
    ).toThrow();
  });
});

describe("TauriAgent.stream", () => {
  it("refuses a late interface action after the user switches conversations", async () => {
    const runFrontendTool = vi.fn().mockResolvedValue({ ok: true, value: null, error: null });
    const detach = copilotBridge.attach(
      {
        runExtras: () => ({ tools: [], context: [] }),
        runFrontendTool,
      },
      "conv2",
    );
    streamRun.mockReturnValue(
      events([
        event(
          {
            type: "tool.frontend_call",
            toolCallId: "c1",
            toolName: "app_rename_conversation",
            args: { title: "Wrong chat" },
          },
          0,
        ),
      ]),
    );
    try {
      await collect(new TauriAgent().stream(input()));
      await vi.waitFor(() => expect(submitFrontendToolResult).toHaveBeenCalled());
      expect(runFrontendTool).not.toHaveBeenCalled();
      expect(submitFrontendToolResult).toHaveBeenCalledWith(
        "run1",
        "c1",
        expect.objectContaining({ ok: false, error: expect.stringMatching(/conversation/i) }),
      );
    } finally {
      detach();
    }
  });

  it("never executes interface actions for an already cancelled run", async () => {
    let cancelledAtInvocation: boolean | undefined;
    const detach = copilotBridge.attach(
      {
        runExtras: () => ({ tools: [], context: [] }),
        runFrontendTool: async (_id, _name, _args, signal) => {
          cancelledAtInvocation = signal.aborted;
          return { ok: false, value: null, error: "Cancelled" };
        },
      },
      "conv1",
    );
    streamRun.mockReturnValue(
      events([
        event(
          {
            type: "tool.frontend_call",
            toolCallId: "c1",
            toolName: "app_new_conversation",
            args: {},
          },
          0,
        ),
      ]),
    );
    const abort = new AbortController();
    abort.abort();
    await collect(new TauriAgent().stream(input(), abort.signal));
    expect(cancelledAtInvocation).toBe(true);
    detach();
  });
  it("preserves malformed tool arguments for schema validation instead of turning them into an empty action", async () => {
    let received: unknown = "not called";
    const detach = copilotBridge.attach(
      {
        runExtras: () => ({ tools: [], context: [] }),
        runFrontendTool: async (_id, _name, args) => {
          received = args;
          return { ok: false, value: null, error: "Invalid arguments" };
        },
      },
      "conv1",
    );
    streamRun.mockReturnValue(
      events([
        event(
          {
            type: "tool.frontend_call",
            toolCallId: "c1",
            toolName: "app_new_conversation",
            args: null,
          },
          0,
        ),
      ]),
    );
    await collect(new TauriAgent().stream(input()));
    expect(received).toBe(null);
    detach();
  });
  it("translates the backend's events into AG-UI events", async () => {
    streamRun.mockReturnValue(
      events([
        event(
          {
            type: "run.started",
            assistantMessageId: "a1",
            userMessageId: "u1",
            provider: "openai",
            model: "m",
          },
          0,
        ),
        event({ type: "message.delta", text: "Hi" }, 1),
        event(
          {
            type: "run.completed",
            parts: [{ type: "text", text: "Hi" }],
            title: null,
            finishReason: "stop",
          },
          2,
        ),
      ]),
    );
    const out = await collect(new TauriAgent().stream(input()));
    expect(out.map((e) => e.type)).toEqual([
      "RUN_STARTED",
      "TEXT_MESSAGE_START",
      "TEXT_MESSAGE_CONTENT",
      "TEXT_MESSAGE_END",
      "CUSTOM",
      "RUN_FINISHED",
    ]);
  });

  it("passes the abort signal on, so Stop reaches the backend", async () => {
    streamRun.mockReturnValue(events([]));
    const abort = new AbortController();
    await collect(new TauriAgent().stream(input(), abort.signal));
    expect(streamRun).toHaveBeenCalledWith(
      expect.objectContaining({ runId: "run1" }),
      abort.signal,
    );
  });

  it("runs an interface tool the model asked for and reports the result to the backend", async () => {
    const handle = {
      runExtras: () => ({ tools: [], context: [] }),
      runFrontendTool: vi.fn().mockResolvedValue({
        ok: true,
        value: { theme: "light" },
        error: null,
      } satisfies FrontendToolOutcome),
    };
    const detach = copilotBridge.attach(handle, "conv1");
    streamRun.mockReturnValue(
      events([
        event(
          {
            type: "tool.proposed",
            toolCallId: "c1",
            toolName: "app_set_theme",
            args: { theme: "light" },
            argsText: '{"theme":"light"}',
          },
          0,
        ),
        event(
          {
            type: "tool.frontend_call",
            toolCallId: "c1",
            toolName: "app_set_theme",
            args: { theme: "light" },
          },
          1,
        ),
        event({ type: "run.completed", parts: [], title: null, finishReason: "stop" }, 2),
      ]),
    );
    await collect(new TauriAgent().stream(input()));
    await vi.waitFor(() => expect(submitFrontendToolResult).toHaveBeenCalled());
    expect(handle.runFrontendTool).toHaveBeenCalledWith(
      "c1",
      "app_set_theme",
      { theme: "light" },
      expect.any(AbortSignal),
    );
    expect(submitFrontendToolResult).toHaveBeenCalledWith("run1", "c1", {
      ok: true,
      value: { theme: "light" },
      error: null,
    });
    detach();
  });

  it("tells the backend when the app cannot run an interface tool yet", async () => {
    streamRun.mockReturnValue(
      events([
        event(
          { type: "tool.frontend_call", toolCallId: "c1", toolName: "app_set_theme", args: {} },
          0,
        ),
        event({ type: "run.completed", parts: [], title: null, finishReason: "stop" }, 1),
      ]),
    );
    await collect(new TauriAgent().stream(input()));
    await vi.waitFor(() => expect(submitFrontendToolResult).toHaveBeenCalled());
    const [, , outcome] = submitFrontendToolResult.mock.calls[0] as [
      string,
      string,
      FrontendToolOutcome,
    ];
    expect(outcome.ok).toBe(false);
    expect(outcome.error).toMatch(/not ready/i);
  });

  it("does not fail the run when a late interface-tool result cannot be delivered", async () => {
    submitFrontendToolResult.mockRejectedValue(new Error("run already finished"));
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    streamRun.mockReturnValue(
      events([
        event({ type: "tool.frontend_call", toolCallId: "c1", toolName: "x", args: {} }, 0),
        event({ type: "run.completed", parts: [], title: null, finishReason: "stop" }, 1),
      ]),
    );
    await expect(collect(new TauriAgent().stream(input()))).resolves.toBeDefined();
    await vi.waitFor(() => expect(warn).toHaveBeenCalled());
  });

  it("aborts interface tools still running when the run ends", async () => {
    let seen: AbortSignal | undefined;
    const detach = copilotBridge.attach(
      {
        runExtras: () => ({ tools: [], context: [] }),
        runFrontendTool: (_id, _name, _args, signal) => {
          seen = signal;
          return new Promise(() => undefined);
        },
      },
      "conv1",
    );
    streamRun.mockReturnValue(
      events([
        event({ type: "tool.frontend_call", toolCallId: "c1", toolName: "slow", args: {} }, 0),
        event({ type: "run.completed", parts: [], title: null, finishReason: "stop" }, 1),
      ]),
    );
    await collect(new TauriAgent().stream(input()));
    expect(seen?.aborted).toBe(true);
    detach();
  });

  it("reuses one native transport instance", () => {
    expect(getAgent()).toBe(getAgent());
  });
});
