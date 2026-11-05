/**
 * The only "model provider" Pi Durable ever sees: one whose api implementation calls Rust.
 *
 * pi-ai's own providers pull the vendor SDKs (openai, anthropic, google, aws) and read API keys;
 * neither belongs in a webview. This provider carries no SDK and no credential. A model turn is a
 * Rust command: Rust reads the key from the keyring, goes through the provider guard and context
 * budget, streams the reply to the UI as `message.delta`, and hands back plain data. Pi receives
 * that data as an assistant message and decides what happens next.
 *
 * Only subpath imports of pi-ai are used here (`/models`, `/utils/*`): the package root re-exports
 * lazy loaders for every vendor SDK, which a bundler would emit as chunks.
 */
import type {
  AssistantMessage,
  AssistantMessageEvent,
  Model,
  Provider,
  ProviderStreams,
  StopReason,
  StreamOptions,
  ToolCall,
} from "@earendil-works/pi-ai";
import { createProvider } from "@earendil-works/pi-ai/models";
import type { ConversationId } from "@earendil-works/pi-durable";
import { createAssistantMessageEventStream } from "@earendil-works/pi-ai/utils/event-stream";

import type { HarnessTurn } from "@/bindings";

export const RUST_PROVIDER_ID = "helios-rust";
export const RUST_MODEL_ID = "turn";
const RUST_API = "helios-rust-turn";

/** The run a Pi conversation belongs to, looked up by the conversation's provider session id. */
export interface RunBinding {
  /** The Rust run currently serving this conversation (changes when a run is revived). */
  runId: string;
  conversationId: ConversationId;
}

export interface TurnBackend {
  /** Run ONE model turn in Rust. May be called again after a restart for the same binding. */
  turn(binding: RunBinding, signal?: AbortSignal): Promise<HarnessTurn>;
}

const rustModel: Model<string> = {
  id: RUST_MODEL_ID,
  name: "Model chosen in Helios",
  api: RUST_API,
  provider: RUST_PROVIDER_ID,
  baseUrl: "rust://helios",
  reasoning: false,
  input: ["text"],
  cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
  // Rust applies the real model's context window; Pi must never decide to compact or trim.
  contextWindow: 10_000_000,
  maxTokens: 1_000_000,
};

const ZERO_USAGE = {
  input: 0,
  output: 0,
  cacheRead: 0,
  cacheWrite: 0,
  totalTokens: 0,
  cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
};

function stopReason(
  finish: string,
  hasCalls: boolean,
): Extract<StopReason, "stop" | "length" | "toolUse"> {
  if (hasCalls) return "toolUse";
  return finish === "length" || finish === "max_steps" ? "length" : "stop";
}

/** The assistant message Pi records for a Rust turn. */
function messageFromTurn(turn: HarnessTurn, modelId: string, timestamp: number): AssistantMessage {
  const content: AssistantMessage["content"] = [];
  if (turn.text) content.push({ type: "text", text: turn.text });
  for (const call of turn.toolCalls) {
    content.push({
      type: "toolCall",
      id: call.id,
      name: call.name,
      arguments: (call.arguments ?? {}) as ToolCall["arguments"],
    });
  }
  const input = turn.inputTokens ?? 0;
  const output = turn.outputTokens ?? 0;
  return {
    role: "assistant",
    content,
    api: RUST_API,
    provider: RUST_PROVIDER_ID,
    model: modelId,
    usage: { ...ZERO_USAGE, input, output, totalTokens: input + output },
    stopReason: stopReason(turn.finishReason, turn.toolCalls.length > 0),
    rawStopReason: turn.finishReason,
    timestamp,
  };
}

function failure(
  modelId: string,
  timestamp: number,
  reason: "aborted" | "error",
  message: string,
): AssistantMessage {
  return {
    role: "assistant",
    content: [],
    api: RUST_API,
    provider: RUST_PROVIDER_ID,
    model: modelId,
    usage: ZERO_USAGE,
    stopReason: reason,
    errorMessage: message,
    timestamp,
  };
}

function abortError(): Error {
  return new DOMException("The model turn was aborted.", "AbortError");
}

function raceAbort<T>(work: Promise<T>, signal?: AbortSignal): Promise<T> {
  if (!signal) return work;
  if (signal.aborted) return Promise.reject(abortError());
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(abortError());
    signal.addEventListener("abort", onAbort, { once: true });
    work.then(resolve, reject).finally(() => signal.removeEventListener("abort", onAbort));
  });
}

/**
 * Events for a finished turn. Rust already streamed the text to the UI; Pi gets the whole block
 * at once, which is what its `pi.live` partial then shows.
 */
function* turnEvents(message: AssistantMessage): Generator<AssistantMessageEvent> {
  yield { type: "start", partial: { ...message, content: [] } };
  const partial: AssistantMessage = { ...message, content: [] };
  for (const [contentIndex, block] of message.content.entries()) {
    if (block.type === "text") {
      partial.content = [...partial.content, { type: "text", text: "" }];
      yield { type: "text_start", contentIndex, partial };
      partial.content = [...partial.content.slice(0, -1), block];
      yield { type: "text_delta", contentIndex, delta: block.text, partial };
      yield { type: "text_end", contentIndex, content: block.text, partial };
    } else if (block.type === "toolCall") {
      yield { type: "toolcall_start", contentIndex, partial };
      partial.content = [...partial.content, block];
      yield { type: "toolcall_end", contentIndex, toolCall: block, partial };
    }
  }
  yield {
    type: "done",
    reason: message.stopReason as "stop" | "length" | "toolUse",
    message,
  };
}

/**
 * Build the provider. `resolve` maps the conversation's provider session id (which pi-durable
 * persists and forwards on every request) to the run it belongs to.
 */
export function createRustProvider(deps: {
  backend: TurnBackend;
  resolve: (sessionId: string | undefined) => RunBinding | undefined;
}): Provider {
  const run = (model: Model<string>, options?: StreamOptions) => {
    const stream = createAssistantMessageEventStream();
    const timestamp = Date.now();
    void (async () => {
      const binding = deps.resolve(options?.sessionId);
      if (!binding) {
        stream.push({
          type: "error",
          reason: "error",
          error: failure(
            model.id,
            timestamp,
            "error",
            "This conversation has no active Helios run.",
          ),
        });
        stream.end();
        return;
      }
      try {
        const turn = await raceAbort(deps.backend.turn(binding, options?.signal), options?.signal);
        for (const event of turnEvents(messageFromTurn(turn, model.id, timestamp)))
          stream.push(event);
        stream.end();
      } catch (error) {
        const aborted = options?.signal?.aborted === true;
        stream.push({
          type: "error",
          reason: aborted ? "aborted" : "error",
          error: failure(
            model.id,
            timestamp,
            aborted ? "aborted" : "error",
            error instanceof Error ? error.message : String(error),
          ),
        });
        stream.end();
      }
    })();
    return stream;
  };
  const streams: ProviderStreams = {
    stream: (model, _context, options) => run(model, options),
    streamSimple: (model, _context, options) => run(model, options),
  };
  return createProvider({
    id: RUST_PROVIDER_ID,
    name: "Helios",
    baseUrl: "rust://helios",
    // Keyless by design: credentials live in Rust and never cross into the webview.
    auth: {
      apiKey: { name: "Helios (managed in the app)", resolve: () => Promise.resolve({ auth: {} }) },
    },
    models: [rustModel],
    api: streams,
  });
}
