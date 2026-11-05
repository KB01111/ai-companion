import type { Message } from "@earendil-works/pi-ai";
import { createModels } from "@earendil-works/pi-ai/models";
import {
  fauxAssistantMessage,
  fauxProvider,
  fauxText,
  fauxToolCall,
} from "@earendil-works/pi-ai/providers/faux";
import { MemoryStorage } from "@earendil-works/pi-durable";
import { describe, expect, it, vi } from "vitest";

import type {
  AgentEvent,
  HarnessOutcome,
  HarnessRunInfo,
  HarnessToolResult,
  HarnessTurn,
  MessagePart,
  StartRunRequest,
} from "@/bindings";

import { event } from "../../../../tests/fixtures";
import { PiRuntime, type ChannelLike, type RustHarnessApi } from "./pi-runtime";

class SharedMemory extends MemoryStorage {
  /** A "restart" reopens the same state, so closing must not discard it. */
  override async close(): Promise<void> {}
}

const request = (runId = "run1"): StartRunRequest => ({
  runId,
  conversationId: "conv1",
  userMessage: { id: "u1", parentId: null, text: "please write the file" },
  assistantMessageId: "a1",
});

const tools: HarnessRunInfo["tools"] = [
  {
    name: "echo",
    description: "Echo text",
    parameters: { type: "object", properties: { text: { type: "string" } }, required: ["text"] },
    interface: false,
  },
  {
    name: "write_text_file",
    description: "Write a file (needs approval)",
    parameters: {
      type: "object",
      properties: { path: { type: "string" }, content: { type: "string" } },
      required: ["path", "content"],
    },
    interface: false,
  },
];

/**
 * A stand-in for the Rust runtime. It owns what the real one owns: the model (here pi-ai's faux
 * provider), the tools, the approval gate and the run's recorded parts. The harness under test
 * only ever sees plain data.
 */
class FakeRust implements RustHarnessApi {
  readonly faux = fauxProvider();
  readonly models = createModels();
  readonly calls: { name: string; args: unknown[] }[] = [];
  readonly executed: string[] = [];
  readonly started: { request: StartRunRequest; seed: MessagePart[] }[] = [];
  readonly outcomes: { runId: string; outcome: HarnessOutcome }[] = [];
  readonly cancelled: string[] = [];
  readonly events: AgentEvent[] = [];
  /** Runs this "process" knows. A restarted Rust starts with none. */
  readonly runs = new Map<string, { parts: MessagePart[]; channel: ChannelLike }>();
  /** Resolves a pending approval. */
  readonly approvals = new Map<string, (approved: boolean) => void>();
  /** A turn in flight when the app dies: the Nth model turn (1-based) never answers. */
  holdOnTurn: number | undefined;
  #turns = 0;

  constructor() {
    this.models.setProvider(this.faux.provider);
  }

  #record(name: string, ...args: unknown[]) {
    this.calls.push({ name, args });
  }

  #emit(runId: string, payload: AgentEvent["payload"]) {
    const run = this.runs.get(runId);
    const e = event(payload, this.events.filter((x) => x.runId === runId).length, runId);
    this.events.push(e);
    run?.channel.onmessage(e as never);
  }

  startRun = vi.fn(() => Promise.resolve());

  startHarnessRun(
    start: { request: StartRunRequest; harness: "piDurable"; seedParts?: MessagePart[] },
    onEvent: ChannelLike,
  ) {
    this.#record("startHarnessRun", start);
    const seed = start.seedParts ?? [];
    this.started.push({ request: start.request, seed });
    this.runs.set(start.request.runId, { parts: [...seed], channel: onEvent });
    this.#emit(start.request.runId, {
      type: "run.started",
      assistantMessageId: "a1",
      userMessageId: "u1",
      provider: "openai",
      model: "gpt-test",
    });
    return Promise.resolve();
  }

  harnessRunInfo(runId: string): Promise<HarnessRunInfo> {
    this.#record("harnessRunInfo", runId);
    return Promise.resolve({ provider: "openai", model: "gpt-test", tools });
  }

  async harnessTurn(runId: string): Promise<HarnessTurn> {
    this.#record("harnessTurn", runId);
    const run = this.runs.get(runId);
    if (!run)
      throw Object.assign(new Error("This run is no longer active."), { code: "not_found" });
    this.#turns += 1;
    if (this.holdOnTurn === this.#turns) await new Promise<never>(() => undefined);
    const messages = [
      { role: "user" as const, content: "please write the file", timestamp: 0 },
      ...this.#contextFrom(run.parts),
    ];
    const reply = await this.models.complete(this.faux.getModel(), { messages });
    const text = reply.content.flatMap((b) => (b.type === "text" ? [b.text] : [])).join("");
    const toolCalls = reply.content.flatMap((b) =>
      b.type === "toolCall" ? [{ id: b.id, name: b.name, arguments: b.arguments as never }] : [],
    );
    if (text) {
      run.parts.push({ type: "text", text });
      this.#emit(runId, { type: "message.delta", text });
    }
    for (const call of toolCalls) {
      run.parts.push({
        type: "tool-call",
        toolCallId: call.id,
        toolName: call.name,
        args: call.arguments,
        argsText: JSON.stringify(call.arguments),
      });
      this.#emit(runId, {
        type: "tool.proposed",
        toolCallId: call.id,
        toolName: call.name,
        args: call.arguments,
        argsText: JSON.stringify(call.arguments),
      });
    }
    this.#emit(runId, {
      type: "message.completed",
      finishReason: toolCalls.length ? "tool_use" : "stop",
    });
    return {
      finishReason: toolCalls.length ? "tool_use" : "stop",
      text,
      toolCalls,
      inputTokens: 5,
      outputTokens: 2,
    };
  }

  /** What Rust rebuilds from its own recorded parts (`expand_assistant`). */
  #contextFrom(parts: MessagePart[]) {
    const out: Message[] = [];
    const zero = {
      input: 0,
      output: 0,
      cacheRead: 0,
      cacheWrite: 0,
      totalTokens: 0,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
    };
    for (const part of parts) {
      if (part.type === "text") {
        out.push({
          role: "assistant",
          content: [{ type: "text", text: part.text }],
          api: "x",
          provider: "x",
          model: "x",
          usage: zero,
          stopReason: "stop",
          timestamp: 0,
        });
      } else if (part.type === "tool-call") {
        out.push({
          role: "assistant",
          content: [
            {
              type: "toolCall",
              id: part.toolCallId,
              name: part.toolName,
              arguments: part.args as never,
            },
          ],
          api: "x",
          provider: "x",
          model: "x",
          usage: zero,
          stopReason: "toolUse",
          timestamp: 0,
        });
        out.push({
          role: "toolResult",
          toolCallId: part.toolCallId,
          toolName: part.toolName,
          content: [
            {
              type: "text",
              text:
                typeof part.result === "string" ? part.result : JSON.stringify(part.result ?? ""),
            },
          ],
          isError: part.isError ?? false,
          timestamp: 0,
        });
      }
    }
    return out;
  }

  async harnessTool(
    runId: string,
    toolCallId: string,
    toolName: string,
    args: unknown,
  ): Promise<HarnessToolResult> {
    this.#record("harnessTool", runId, toolCallId, toolName, args);
    const run = this.runs.get(runId);
    if (!run)
      throw Object.assign(new Error("This run is no longer active."), { code: "not_found" });
    const finish = (result: HarnessToolResult) => {
      const part = run.parts.find((p) => p.type === "tool-call" && p.toolCallId === toolCallId);
      if (part?.type === "tool-call") {
        part.result = result.content;
        part.isError = result.isError;
      }
      this.#emit(
        runId,
        result.isError
          ? { type: "tool.failed", toolCallId, kind: "denied", message: result.content }
          : { type: "tool.completed", toolCallId, result: result.content },
      );
      return result;
    };
    if (toolName === "write_text_file") {
      // The approval gate: nothing runs until a human decides, bound to the call being shown.
      const approved = await new Promise<boolean>((resolve) =>
        this.approvals.set(toolCallId, resolve),
      );
      if (!approved)
        return finish({ isError: true, content: "The action was rejected by the user." });
    }
    this.executed.push(toolName);
    return finish({ isError: false, content: `ran ${toolName}` });
  }

  harnessFinish(runId: string, outcome: HarnessOutcome): Promise<void> {
    this.#record("harnessFinish", runId, outcome);
    this.outcomes.push({ runId, outcome });
    const payload: AgentEvent["payload"] =
      outcome.kind === "completed"
        ? {
            type: "run.completed",
            finishReason: outcome.finishReason ?? "stop",
            title: null,
            parts: [],
          }
        : outcome.kind === "cancelled"
          ? { type: "run.cancelled", parts: [] }
          : {
              type: "run.failed",
              code: "internal",
              message: outcome.message ?? "",
              retryable: false,
              parts: [],
            };
    this.#emit(runId, payload);
    this.runs.delete(runId);
    return Promise.resolve();
  }

  cancelRun(runId: string): Promise<void> {
    this.#record("cancelRun", runId);
    this.cancelled.push(runId);
    return Promise.resolve();
  }
}

const noChannel = (): ChannelLike => ({ onmessage: () => undefined });

async function until(check: () => boolean, what: string, ms = 5000) {
  const deadline = Date.now() + ms;
  while (!check()) {
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 10));
  }
}

async function open(rust: FakeRust, storage = new SharedMemory()) {
  const runtime = await PiRuntime.open({ api: rust, storage, headlessChannel: noChannel });
  return { runtime, storage };
}

describe("Pi Durable as the agent loop", () => {
  it("runs a plain answer: Rust streams the text, Pi settles, Rust persists and ends the run", async () => {
    const rust = new FakeRust();
    rust.faux.setResponses([fauxAssistantMessage([fauxText("Paris.")])]);
    const { runtime } = await open(rust);
    const channel = noChannel();
    await runtime.begin(request(), channel);
    await until(() => rust.outcomes.length === 1, "the run to end");
    expect(rust.outcomes[0]).toMatchObject({
      runId: "run1",
      outcome: { kind: "completed", finishReason: "stop" },
    });
    expect(rust.events.map((e) => e.payload.type)).toEqual([
      "run.started",
      "message.delta",
      "message.completed",
      "run.completed",
    ]);
    // Per-run sequence is Rust's alone: contiguous from 0.
    expect(rust.events.map((e) => e.seq)).toEqual([0, 1, 2, 3]);
    await runtime.close();
  });

  it("blocks a gated tool until it is approved, then continues the loop to the answer", async () => {
    const rust = new FakeRust();
    rust.faux.setResponses([
      fauxAssistantMessage([fauxToolCall("write_text_file", { path: "a.txt", content: "hi" })], {
        stopReason: "toolUse",
      }),
      fauxAssistantMessage([fauxText("Written.")]),
    ]);
    const { runtime } = await open(rust);
    await runtime.begin(request(), noChannel());
    await until(() => rust.approvals.size === 1, "the approval request");
    // The model asked, Pi dispatched the call to Rust, and Rust is holding it at the gate.
    expect(rust.executed).toEqual([]);
    expect(rust.outcomes).toEqual([]);
    [...rust.approvals.values()][0]!(true);
    await until(() => rust.outcomes.length === 1, "the run to end");
    expect(rust.executed).toEqual(["write_text_file"]);
    expect(rust.outcomes[0]!.outcome).toMatchObject({ kind: "completed" });
    // The call id Pi dispatched is the id Rust proposed, so approvals line up.
    const tool = rust.calls.find((c) => c.name === "harnessTool")!;
    const proposed = rust.events.find((e) => e.payload.type === "tool.proposed")!.payload;
    expect(proposed.type === "tool.proposed" && tool.args[1] === proposed.toolCallId).toBe(true);
    await runtime.close();
  });

  it("tells the model when a tool is rejected, and the run still finishes", async () => {
    const rust = new FakeRust();
    rust.faux.setResponses([
      fauxAssistantMessage([fauxToolCall("write_text_file", { path: "a.txt", content: "hi" })], {
        stopReason: "toolUse",
      }),
      fauxAssistantMessage([fauxText("Understood, I did not write it.")]),
    ]);
    const { runtime } = await open(rust);
    await runtime.begin(request(), noChannel());
    await until(() => rust.approvals.size === 1, "the approval request");
    [...rust.approvals.values()][0]!(false);
    await until(() => rust.outcomes.length === 1, "the run to end");
    expect(rust.executed).toEqual([]);
    expect(rust.outcomes[0]!.outcome.kind).toBe("completed");
    await runtime.close();
  });

  it("ends the run as failed with Rust's message when a model turn fails", async () => {
    const rust = new FakeRust();
    rust.faux.setResponses([]);
    vi.spyOn(rust, "harnessTurn").mockRejectedValue(new Error("Rate limit reached."));
    const { runtime } = await open(rust);
    await runtime.begin(request(), noChannel());
    await until(() => rust.outcomes.length === 1, "the run to end");
    expect(rust.outcomes[0]!.outcome).toMatchObject({
      kind: "failed",
      message: "Rate limit reached.",
    });
    await runtime.close();
  });

  it("cancels: Rust stops the turn in flight and the run ends cancelled", async () => {
    const rust = new FakeRust();
    rust.holdOnTurn = 1;
    const { runtime } = await open(rust);
    const stop = new AbortController();
    await runtime.begin(request(), noChannel(), stop.signal);
    await until(() => rust.calls.some((c) => c.name === "harnessTurn"), "the turn to start");
    stop.abort();
    await until(() => rust.outcomes.length === 1, "the run to end");
    expect(rust.cancelled).toEqual(["run1"]);
    expect(rust.outcomes[0]!.outcome.kind).toBe("cancelled");
    await runtime.close();
  });

  it("never hands a credential to the webview", async () => {
    const rust = new FakeRust();
    rust.faux.setResponses([fauxAssistantMessage([fauxText("ok")])]);
    const { runtime } = await open(rust);
    await runtime.begin(request(), noChannel());
    await until(() => rust.outcomes.length === 1, "the run to end");
    const wire = JSON.stringify(rust.calls);
    expect(wire).not.toMatch(/apiKey|api_key|sk-|authorization|bearer/i);
    await runtime.close();
  });

  it("resumes a run cut off mid-turn: Pi continues, Rust is revived with what the run already did", async () => {
    const storage = new SharedMemory();
    const before = new FakeRust();
    before.faux.setResponses([
      fauxAssistantMessage([fauxToolCall("echo", { text: "one" })], { stopReason: "toolUse" }),
      fauxAssistantMessage([fauxText("never produced before the crash")]),
    ]);
    before.holdOnTurn = 2;
    const first = await open(before, storage);
    await first.runtime.begin(request(), noChannel());
    // The second model turn is in flight when the app dies.
    await until(
      () => before.calls.filter((c) => c.name === "harnessTurn").length === 2,
      "the second turn to start",
    );
    await first.runtime.close();

    // A new process: Rust lost the run, only Pi's durable state is left.
    const after = new FakeRust();
    after.faux.setResponses([fauxAssistantMessage([fauxText("Recovered answer.")])]);
    const second = await open(after, storage);
    expect(await second.runtime.recover()).toBe(1);
    await until(() => after.outcomes.length === 1, "the recovered run to end");

    // Rust was asked to revive the run under a new id, seeded with the finished tool round.
    expect(after.started).toHaveLength(1);
    const revived = after.started[0]!;
    expect(revived.request.runId).toBe("run1-r1");
    expect(revived.request.frontendTools ?? []).toEqual([]);
    expect(revived.seed).toEqual([
      expect.objectContaining({ type: "tool-call", toolName: "echo", result: "ran echo" }),
    ]);
    expect(after.outcomes[0]).toMatchObject({ runId: "run1-r1", outcome: { kind: "completed" } });
    await second.runtime.close();
  });
});
