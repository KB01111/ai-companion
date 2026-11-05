/**
 * Pi Durable as the agent loop, with Rust as the owner of everything that needs trust.
 *
 * What lives where:
 *
 * * **Pi (webview, IndexedDB)** owns the loop of one run: when to ask the model again, which tool
 *   calls to run, when the run is over, and a durable checkpoint of all that, so a run cut off by a
 *   crash or reload continues from its last step.
 * * **Rust** owns API keys, the provider call, tool execution, approvals (bound to a params hash),
 *   the sandbox, the audit trail, the event stream the UI renders, and the persisted history.
 *   Pi reaches Rust only through the `harness_*` commands; it never holds a key and never runs a
 *   tool itself. A Pi conversation is scoped to ONE run, so Pi's transcript is never a second copy
 *   of the chat history that could drift from Rust's.
 *
 * A turn is Rust's `harness_turn`, a tool call is Rust's `harness_tool`; both are driven from Pi
 * by the custom provider ({@link createRustProvider}) and the tool extension below.
 */
import type { Context, JsonValue } from "@earendil-works/chord";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { createModels } from "@earendil-works/pi-ai/models";
import {
  createRegistry,
  defineExtension,
  defineTool,
  Harness,
  ProviderDoc,
  type Conversation,
  type ConversationId,
  type EntryRecord,
  type Storage,
  type Submission,
  type SubmissionRecord,
} from "@earendil-works/pi-durable";

import type {
  HarnessOutcome,
  HarnessRunInfo,
  HarnessToolResult,
  HarnessToolSpec,
  HarnessTurn,
  MessagePart,
  StartRunRequest,
} from "@/bindings";

import {
  createRustProvider,
  RUST_MODEL_ID,
  RUST_PROVIDER_ID,
  type RunBinding,
  type TurnBackend,
} from "./rust-provider";
import { seedPartsFromMessages } from "./seed";

/** The subset of the Rust commands Pi needs. `api` from `@/lib/tauri` satisfies it. */
export interface RustHarnessApi {
  /** The Rust rig runtime, used when this window cannot own Pi's database. */
  startRun(request: StartRunRequest, onEvent: ChannelLike): Promise<unknown>;
  startHarnessRun(
    start: { request: StartRunRequest; harness: "piDurable"; seedParts?: MessagePart[] },
    onEvent: ChannelLike,
  ): Promise<unknown>;
  harnessRunInfo(runId: string): Promise<HarnessRunInfo>;
  harnessTurn(runId: string): Promise<HarnessTurn>;
  harnessTool(
    runId: string,
    toolCallId: string,
    toolName: string,
    args: unknown,
  ): Promise<HarnessToolResult>;
  harnessFinish(runId: string, outcome: HarnessOutcome): Promise<unknown>;
  cancelRun(runId: string): Promise<unknown>;
}

/** What a Tauri `Channel` is to us: Rust writes events to it. */
export interface ChannelLike {
  onmessage: (event: never) => void;
}

/** Entry kind holding what is needed to revive a run in a new process. */
const REVISION_ENTRY_KIND = "helios.revision";
const RUN_ENTRY_KIND = "helios.run";

/** Same number the Rust loop uses for `max_steps`, so a runaway tool loop ends the same way. */
const MAX_TOOL_ROUNDS = 8;

const CTX: Context = BACKGROUND_CONTEXT;

/** What a run entry stores. All of it is already known to the webview. */
interface RunEntryData {
  request: StartRunRequest;
  tools: HarnessToolSpec[];
  /** Bumped on every revival: Rust refuses a reused run id, so each revival gets its own. */
  revision: number;
}

interface LiveRun extends RunBinding {
  request: StartRunRequest;
  tools: HarnessToolSpec[];
  revision: number;
  baseRunId: string;
  conversation: Conversation;
  /** Aborted when the UI stops the run. */
  signal?: AbortSignal;
  lastFinish: string;
  lastError?: string;
  finished: boolean;
}

export interface PiRuntimeOptions {
  api: RustHarnessApi;
  /** Where Pi's durable state lives: IndexedDB in the app, memory in tests. */
  storage: Storage;
  /** A channel for runs Pi revives with no window attached; its events only feed Rust's own observers. */
  headlessChannel: () => ChannelLike;
}

function describeError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function isUnknownRun(error: unknown): boolean {
  const code = (error as { code?: string } | null)?.code;
  // `ErrorCode` is serialised in snake_case by the backend.
  return code === "not_found";
}

function textOf(content: unknown): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .map((block: { type?: string; text?: string }) =>
      block.type === "text" ? (block.text ?? "") : "",
    )
    .join("");
}

export class PiRuntime {
  readonly #api: RustHarnessApi;
  readonly #options: PiRuntimeOptions;
  readonly #registry = createRegistry();
  readonly #tools = new Map<string, HarnessToolSpec>();
  readonly #bySession = new Map<string, LiveRun>();
  readonly #byConversation = new Map<ConversationId, LiveRun>();
  #harness!: Harness;

  private constructor(options: PiRuntimeOptions) {
    this.#api = options.api;
    this.#options = options;
  }

  static async open(options: PiRuntimeOptions): Promise<PiRuntime> {
    const runtime = new PiRuntime(options);
    await runtime.#init();
    return runtime;
  }

  async #init(): Promise<void> {
    const models = createModels();
    const backend: TurnBackend = { turn: (binding, signal) => this.#turn(binding, signal) };
    models.setProvider(
      createRustProvider({ backend, resolve: (sessionId) => this.#bySession.get(sessionId ?? "") }),
    );
    this.#harness = await Harness.open(
      this.#options.storage,
      {
        models,
        registry: this.#registry,
        settings: {
          // Tools of one call share a single "current call" slot in Rust, so they run in turn.
          toolExecution: "sequential",
          // Rust retries transient provider failures itself, before any output was produced. A
          // second layer here would re-ask for a turn whose partial text Rust already recorded.
          retry: { enabled: false },
          // The context belongs to Rust (budget, summarising); Pi must never rewrite it.
          compaction: { enabled: false, backgroundTokens: 0 },
          afterFailedRun: "withdraw",
        },
      },
      CTX,
    );
  }

  /** Whether `runId` (or a run it was revived from) is driven by this process. */
  has(conversationId: ConversationId): boolean {
    return this.#byConversation.has(conversationId);
  }

  async close(): Promise<void> {
    await this.#harness.close(CTX);
  }

  // -- the model turn ---------------------------------------------------------------------

  async #turn(binding: RunBinding, signal?: AbortSignal): Promise<HarnessTurn> {
    const run = this.#byConversation.get(binding.conversationId);
    try {
      const turn = await this.#api.harnessTurn(binding.runId);
      if (run) run.lastFinish = turn.finishReason;
      return turn;
    } catch (error) {
      if (!run || signal?.aborted || !isUnknownRun(error)) {
        if (run) run.lastError = describeError(error);
        throw error;
      }
      // Rust no longer knows the run (the app was restarted): revive it with what Pi recorded.
      await this.#revive(run);
      try {
        const turn = await this.#api.harnessTurn(run.runId);
        run.lastFinish = turn.finishReason;
        return turn;
      } catch (retryError) {
        run.lastError = describeError(retryError);
        throw retryError;
      }
    }
  }

  /** Start a fresh Rust run for a Pi conversation whose previous Rust run is gone. */
  async #revive(run: LiveRun): Promise<void> {
    const context = await run.conversation.context(CTX);
    const seed = seedPartsFromMessages(context.messages);
    run.revision += 1;
    run.runId = `${run.baseRunId}-r${run.revision}`;
    // Rust refuses a reused run id, so the revision must survive another crash before the new
    // run starts: it is recorded durably first.
    await run.conversation.submit(
      { type: "write", entry: { kind: REVISION_ENTRY_KIND, data: { revision: run.revision } } },
      CTX,
    );
    // Interface tools need a window that is attached to the run; a revived run has none.
    const request: StartRunRequest = { ...run.request, runId: run.runId, frontendTools: [] };
    await this.#api.startHarnessRun(
      { request, harness: "piDurable", seedParts: seed },
      this.#options.headlessChannel(),
    );
    run.tools = run.tools.filter((tool) => !tool.interface);
  }

  // -- tools ------------------------------------------------------------------------------

  #installTools(specs: HarnessToolSpec[]): void {
    for (const spec of specs) this.#tools.set(spec.name, spec);
    const tools = [...this.#tools.values()].map((spec) =>
      defineTool({
        name: spec.name,
        description: spec.description,
        parameters: spec.parameters as object,
        // A tool call is never replayed after a crash: the model is told it was interrupted
        // instead of the action running twice.
        replay: "unsafe",
        execute: async (args, api) => {
          const run = this.#byConversation.get(api.conversationId);
          if (!run) throw new Error("This tool call no longer belongs to an active run.");
          const result = await this.#api.harnessTool(run.runId, api.callId, spec.name, args);
          if (result.isError) throw new Error(result.content);
          return { output: [{ type: "text" as const, text: result.content }] };
        },
      }),
    );
    this.#registry.install(defineExtension({ name: "helios-rust-tools", tools }));
  }

  // -- runs -------------------------------------------------------------------------------

  /**
   * Start a run: Rust prepares the run and its context, Pi creates a conversation for it and
   * takes over the loop. Returns once Rust accepted the run; the loop continues on its own and
   * ends the run in Rust when Pi settles.
   */
  async begin(request: StartRunRequest, channel: ChannelLike, signal?: AbortSignal): Promise<void> {
    await this.#api.startHarnessRun({ request, harness: "piDurable" }, channel);
    try {
      const info = await this.#api.harnessRunInfo(request.runId);
      this.#installTools(info.tools);
      const data: RunEntryData = { request, tools: info.tools, revision: 0 };
      const conversation = await this.#harness.createConversation(
        {
          ownership: { kind: "ownerless" },
          agent: {
            model: { provider: RUST_PROVIDER_ID, modelId: RUST_MODEL_ID },
            tools: info.tools.map((tool) => this.#registeredTool(tool.name)),
            maxTurns: MAX_TOOL_ROUNDS,
          },
          init: async (tx, conversationId) => {
            await tx.appendEntry(conversationId, {
              kind: RUN_ENTRY_KIND,
              data: JSON.parse(JSON.stringify(data)) as JsonValue,
            });
          },
        },
        CTX,
      );
      const run = await this.#track(conversation, { ...data, baseRunId: request.runId }, signal);
      void this.#drive(run, request.userMessage.text);
    } catch (error) {
      // Rust already accepted the run; never leave it waiting for a harness that did not start.
      await this.#fail(request.runId, error);
      throw error;
    }
  }

  #registeredTool(name: string) {
    const entry = this.#registry
      .snapshot()
      .tools()
      .find((e) => e.tool.name === name);
    if (!entry) throw new Error(`Tool ${name} was not registered.`);
    return entry.tool;
  }

  async #track(
    conversation: Conversation,
    data: RunEntryData & { baseRunId: string },
    signal?: AbortSignal,
  ): Promise<LiveRun> {
    const provider = await this.#harness.snapshot(ProviderDoc, conversation.id, CTX);
    const sessionId = provider?.sessionId;
    if (!sessionId) throw new Error("The Pi conversation has no provider session.");
    const run: LiveRun = {
      conversationId: conversation.id,
      runId: data.revision === 0 ? data.baseRunId : `${data.baseRunId}-r${data.revision}`,
      request: data.request,
      tools: data.tools,
      revision: data.revision,
      baseRunId: data.baseRunId,
      conversation,
      lastFinish: "stop",
      finished: false,
      ...(signal ? { signal } : {}),
    };
    this.#bySession.set(sessionId, run);
    this.#byConversation.set(conversation.id, run);
    if (signal?.aborted) void this.#abort(run);
    else signal?.addEventListener("abort", () => void this.#abort(run), { once: true });
    return run;
  }

  async #abort(run: LiveRun): Promise<void> {
    // Rust stops the model turn or tool in flight; Pi stops its own task.
    await this.#api.cancelRun(run.runId).catch(() => undefined);
    await run.conversation.abort(CTX).catch(() => undefined);
  }

  async #drive(run: LiveRun, text: string): Promise<void> {
    try {
      const submission = await run.conversation.submit(
        // The request id makes a retried submit (after a restart) find this very submission.
        { type: "input", content: text, requestId: run.baseRunId },
        CTX,
      );
      await this.#settle(run, submission);
    } catch (error) {
      await this.#finish(run, {
        kind: "failed",
        finishReason: null,
        message: describeError(error),
      });
    }
  }

  async #settle(run: LiveRun, submission: Submission): Promise<void> {
    const settled = await submission.wait(CTX);
    if (settled.status === "done") {
      return this.#finish(run, { kind: "completed", finishReason: run.lastFinish, message: null });
    }
    if (run.signal?.aborted || settled.reason === "aborted") {
      return this.#finish(run, { kind: "cancelled", finishReason: null, message: null });
    }
    if (settled.reason === "turn_limit") {
      return this.#finish(run, { kind: "completed", finishReason: "max_steps", message: null });
    }
    return this.#finish(run, {
      kind: "failed",
      finishReason: null,
      message: run.lastError ?? `The agent loop ended without an answer (${settled.reason}).`,
    });
  }

  async #finish(run: LiveRun, outcome: HarnessOutcome): Promise<void> {
    if (run.finished) return;
    run.finished = true;
    try {
      await this.#api.harnessFinish(run.runId, outcome);
    } catch (error) {
      // The run may have ended on its own (cancelled, app closing); there is nothing to retry.
      if (!isUnknownRun(error)) console.warn("could not report the end of a run", error);
    }
    this.#forget(run);
  }

  async #fail(runId: string, error: unknown): Promise<void> {
    await this.#api
      .harnessFinish(runId, { kind: "failed", finishReason: null, message: describeError(error) })
      .catch(() => undefined);
  }

  #forget(run: LiveRun): void {
    for (const [session, live] of this.#bySession)
      if (live === run) this.#bySession.delete(session);
    this.#byConversation.delete(run.conversationId);
  }

  // -- recovery ---------------------------------------------------------------------------

  /**
   * Pick up runs a previous process left unfinished. Each one gets its Pi conversation
   * re-attached; Pi then continues from its last checkpoint, and its first model turn finds that
   * Rust lost the run and revives it (see {@link PiRuntime.#turn}).
   */
  async recover(): Promise<number> {
    const inspection = await this.#harness.inspect(CTX);
    const open = inspection.submissions.filter(
      (s: SubmissionRecord) =>
        s.type === "input" && (s.status === "queued" || s.status === "placed"),
    );
    let recovered = 0;
    for (const submission of open) {
      const conversation = await this.#harness.conversation(submission.conversationId, CTX);
      if (!conversation || this.#byConversation.has(conversation.id)) continue;
      const data = await this.#readRunEntry(conversation);
      if (!data) continue;
      this.#installTools(data.tools);
      const run = await this.#track(conversation, { ...data, baseRunId: data.request.runId });
      const resumed = await this.#harness.submission(submission.id, CTX);
      if (resumed)
        void this.#settle(run, resumed).catch((error: unknown) =>
          this.#finish(run, { kind: "failed", finishReason: null, message: describeError(error) }),
        );
      recovered += 1;
    }
    this.#harness.resume();
    return recovered;
  }

  async #readRunEntry(conversation: Conversation): Promise<RunEntryData | undefined> {
    const view = await conversation.context(CTX);
    const entry = view.entries.find((e: EntryRecord) => e.kind === RUN_ENTRY_KIND);
    if (!entry) return undefined;
    const data = entry.data as unknown as RunEntryData;
    const revision = Math.max(
      data.revision,
      ...view.entries
        .filter((e: EntryRecord) => e.kind === REVISION_ENTRY_KIND)
        .map((e: EntryRecord) => (e.data as { revision: number }).revision),
    );
    return { ...data, revision };
  }

  /** The text of the answer Pi settled on, for tests and diagnostics. */
  async answerOf(conversationId: ConversationId): Promise<string | undefined> {
    const conversation = await this.#harness.conversation(conversationId, CTX);
    if (!conversation) return undefined;
    const view = await conversation.context(CTX);
    const last = [...view.messages].reverse().find((m) => m.role === "assistant");
    return last ? textOf(last.content) : undefined;
  }
}
