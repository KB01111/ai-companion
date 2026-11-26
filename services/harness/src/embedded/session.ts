import { mkdirSync } from "node:fs";
import path from "node:path";
import { bootstrapHarness, type BootstrapHarnessOptions, type BootstrappedHarness } from "../index.js";
import { customProviderModelSpec, validateCustomProvider } from "../runtime/custom-provider.js";
import type { HarnessEvent } from "../contracts/harness-port.js";
import { createHostToolPack, HOST_TOOL_PACK_NAME, type HostToolBridge, type HostToolOutcome } from "./host-tools.js";
import {
	EMBEDDED_LIMITS,
	EMBEDDED_PROTOCOL_VERSION,
	parseHostMessage,
	type HostMessage,
	type RunRequest,
	type SidecarMessage,
} from "./protocol.js";

export interface EmbeddedSessionOptions {
	/** Host messages, one decoded line at a time. Ends when the host closes the pipe. */
	readonly lines: AsyncIterable<string>;
	readonly write: (message: SidecarMessage) => void;
	/** Model API key; never logged and never written to the wire. */
	readonly apiKey?: string;
	/** Scratch directory owned by the host for this run (artifacts). Deleted by the host afterwards. */
	readonly dataDir: string;
	/** Read-only catalogue of `SKILL.md` skills shipped with the app. */
	readonly skillsDir: string;
	/** Extra bootstrap options (tests inject offline models here). Never set by the production entry point. */
	readonly bootstrap?: Partial<BootstrapHarnessOptions>;
}

const TENANT = {
	tenantId: "helios",
	userId: "local",
	// No memory:* or domain:* grants: the host keeps its own approval-gated memory. `mcp:*` is granted because the
	// guard maps every tool named `mcp_*` to it, and hosts name their own integration tools that way; the harness
	// itself has no MCP servers configured here and the host still approves every call.
	permissions: ["artifacts:read", "skills:read", "subagent:spawn", "advisor:consult", "mcp:read", "mcp:write"],
} as const;

const BUILT_IN_PACKS = ["artifacts", "planning", "subagents"] as const;

class BridgeClosedError extends Error {
	constructor(reason: string) {
		super(reason);
		this.name = "BridgeClosedError";
	}
}

/** Request/response multiplexer for host tool calls. */
class PendingHostCalls implements HostToolBridge {
	private readonly pending = new Map<
		string,
		{ resolve: (outcome: HostToolOutcome) => void; reject: (error: Error) => void }
	>();
	private closedReason: string | undefined;

	constructor(private readonly send: (message: SidecarMessage) => void) {}

	call(callId: string, name: string, args: Readonly<Record<string, unknown>>): Promise<HostToolOutcome> {
		if (this.closedReason !== undefined) return Promise.reject(new BridgeClosedError(this.closedReason));
		if (this.pending.has(callId)) return Promise.reject(new Error("Duplicate host tool call id."));
		return new Promise<HostToolOutcome>((resolve, reject) => {
			this.pending.set(callId, { resolve, reject });
			this.send({ type: "host_tool", callId, name, args });
		});
	}

	/** Returns false for an id nobody is waiting for (late or forged reply). */
	settle(callId: string, outcome: HostToolOutcome): boolean {
		const entry = this.pending.get(callId);
		if (!entry) return false;
		this.pending.delete(callId);
		entry.resolve(outcome);
		return true;
	}

	close(reason: string): void {
		this.closedReason ??= reason;
		for (const entry of this.pending.values()) entry.reject(new BridgeClosedError(reason));
		this.pending.clear();
	}
}

function totalUsage(usage: Awaited<ReturnType<BootstrappedHarness["harness"]["getUsage"]>>): {
	input: number;
	output: number;
} {
	let input = 0;
	let output = 0;
	for (const bucket of Object.values(usage.models)) {
		input += bucket.input + bucket.cacheRead + bucket.cacheWrite;
		output += bucket.output;
	}
	return { input, output };
}

/**
 * Translates harness watch events into sidecar messages. Host tools are skipped: the host already knows them.
 *
 * Streamed text is reconciled against each committed assistant message, so the deltas the host receives always add
 * up to exactly what the model said, even when the provider answered faster than the watcher publishes partial
 * state (the harness may then report the message only once it is committed).
 */
class EventForwarder {
	private readonly seen = new Map<string, "started" | "ended">();
	/** Text already forwarded for the assistant message currently being streamed. */
	private streamed = "";

	constructor(
		private readonly send: (message: SidecarMessage) => void,
		private readonly hostTools: ReadonlySet<string>,
	) {}

	private emitText(delta: string): void {
		if (delta) this.send({ type: "text", delta });
	}

	handle(event: HarnessEvent): void {
		if (event.type === "text_delta") {
			if (event.fullText.startsWith(this.streamed)) {
				this.emitText(event.fullText.slice(this.streamed.length));
			} else {
				// A new message (or a retried generation) started streaming.
				this.emitText(event.delta);
			}
			this.streamed = event.fullText;
			return;
		}
		if (event.type === "entry_appended") {
			if (event.entry.role === "assistant") {
				const text = event.entry.text ?? "";
				if (text.startsWith(this.streamed)) this.emitText(text.slice(this.streamed.length));
				else if (this.streamed === "") this.emitText(text);
				this.streamed = "";
			}
			return;
		}
		if (event.type !== "tool_update") return;
		const slot = event.slot;
		if (this.hostTools.has(slot.toolName)) return;
		const state = this.seen.get(slot.callId);
		if (state === undefined) {
			this.seen.set(slot.callId, "started");
			this.send({ type: "tool_start", callId: slot.callId, name: slot.toolName });
		}
		if (slot.status === "done" && this.seen.get(slot.callId) !== "ended") {
			this.seen.set(slot.callId, "ended");
			this.send({
				type: "tool_end",
				callId: slot.callId,
				name: slot.toolName,
				isError: false,
				output: (slot.output ?? "").slice(0, EMBEDDED_LIMITS.maxToolResultChars),
			});
		}
	}
}

/**
 * Runs exactly one agent run, then returns the process exit code. The host sends `run` first, then answers
 * `host_tool` requests with `tool_result` and may `abort` at any time.
 */
export async function runEmbeddedSession(options: EmbeddedSessionOptions): Promise<number> {
	const { write } = options;
	write({ type: "ready", protocol: EMBEDDED_PROTOCOL_VERSION });

	const bridge = new PendingHostCalls(write);
	const abort = new AbortController();
	let runStarted = false;
	let resolveRun: ((request: RunRequest | undefined) => void) | undefined;
	const runArrived = new Promise<RunRequest | undefined>((resolve) => {
		resolveRun = resolve;
	});
	let abortHandler: (() => void) | undefined;
	let inputClosed = false;
	let protocolError: string | undefined;

	const handle = (message: HostMessage): void => {
		switch (message.type) {
			case "run":
				if (runStarted) {
					protocolError = "A second run was sent to a single-run session.";
					abort.abort();
					return;
				}
				runStarted = true;
				resolveRun?.(message);
				return;
			case "tool_result":
				bridge.settle(message.callId, { isError: message.isError, content: message.content });
				return;
			case "abort":
				abort.abort();
				abortHandler?.();
		}
	};

	// Read the host's messages for the whole session.
	const reader = (async () => {
		try {
			for await (const line of options.lines) {
				if (!line.trim()) continue;
				try {
					handle(parseHostMessage(line));
				} catch (error) {
					protocolError = `Invalid host message: ${error instanceof Error ? error.message : "unknown error"}`;
					abort.abort();
					abortHandler?.();
					return;
				}
			}
		} finally {
			// The host closed the pipe (it exited, or is done with us): nothing can answer tool calls any more.
			inputClosed = true;
			bridge.close("The host closed its connection.");
			abort.abort();
			abortHandler?.();
			resolveRun?.(undefined);
		}
	})();

	const request = await runArrived;
	if (!request) {
		await reader;
		if (protocolError) write({ type: "error", message: protocolError });
		return protocolError ? 1 : 0;
	}

	let runtime: BootstrappedHarness | undefined;
	try {
		validateCustomProvider({ ...request.provider, apiKey: undefined });
		const provider = { ...request.provider, ...(options.apiKey ? { apiKey: options.apiKey } : {}) };
		const providerModel = customProviderModelSpec(provider);
		const hostPack = createHostToolPack(request.tools, bridge);
		const artifactsDir = path.join(options.dataDir, "artifacts");
		mkdirSync(artifactsDir, { recursive: true });

		const { config: configOverride, ...overrides } = options.bootstrap ?? {};
		runtime = await bootstrapHarness({
			customProvider: provider,
			extraToolPacks: [hostPack],
			// Exclude hostile or noisy background machinery: one short-lived run owns this process.
			improvements: false,
			sleepCycleScheduler: false,
			autoResume: false,
			registerRealProviders: false,
			security: { readOnlyTools: request.tools.filter((tool) => tool.readOnly).map((tool) => tool.name) },
			config: {
				mainModel: providerModel,
				fastModel: providerModel,
				useMockModels: false,
				piDbPath: ":memory:",
				appDbPath: ":memory:",
				artifactsDir,
				skillsDir: options.skillsDir,
				codemodeEnabled: false,
				verifierEnabled: false,
				sleepCycleSchedulerEnabled: false,
				logLevel: "warn",
				...(request.maxTurns ? { defaultMaxTurns: request.maxTurns } : {}),
				...configOverride,
			},
			...overrides,
		});

		const { harness } = runtime;
		const model = runtime.config.mainModel;
		const conversation = await harness.createConversation({
			tenant: { ...TENANT, permissions: [...TENANT.permissions] },
			model,
			...(request.instructions ? { instructions: request.instructions } : {}),
			enabledToolPacks: [...BUILT_IN_PACKS, ...(request.tools.length > 0 ? [HOST_TOOL_PACK_NAME] : [])],
			...(request.maxTurns ? { maxTurns: request.maxTurns } : {}),
		});
		abortHandler = () => {
			bridge.close("The run was cancelled.");
			void harness.abortConversation(conversation.conversationId).catch(() => undefined);
		};
		if (abort.signal.aborted) abortHandler();

		const forwarder = new EventForwarder(write, new Set(request.tools.map((tool) => tool.name)));
		let watching: () => void = () => undefined;
		const attached = new Promise<void>((resolve) => {
			watching = resolve;
		});
		const watcher = (async () => {
			try {
				for await (const event of harness.watchConversation(conversation.conversationId, abort.signal)) {
					watching();
					forwarder.handle(event);
				}
			} catch {
				// A closed or aborted stream is the normal end of watching.
			} finally {
				watching();
			}
		})();
		// Subscribe before the first request so no streamed text is missed (the first event is the snapshot).
		await Promise.race([attached, new Promise<void>((resolve) => setTimeout(resolve, 2_000).unref())]);

		// An abort (or a vanished host) that arrived during startup must not spend a single model call.
		if (abort.signal.aborted || inputClosed) {
			write({ type: "done", status: "unanswered", answer: "", reason: "aborted" });
			abort.abort();
			await watcher;
			return 0;
		}

		const settled = await harness.submitAndWait({
			conversationId: conversation.conversationId,
			content: request.message,
			requestId: request.runId,
		});
		const usage = totalUsage(await harness.getUsage());
		write({ type: "usage", ...usage });
		const cancelled = abort.signal.aborted || inputClosed;
		write({
			type: "done",
			status: settled.status === "done" && !cancelled ? "done" : "unanswered",
			answer: settled.answerText ?? "",
			...(settled.reason ? { reason: settled.reason } : cancelled ? { reason: "aborted" } : {}),
			...(typeof settled.detail === "string" ? { detail: settled.detail.slice(0, 2_000) } : {}),
		});
		abort.abort();
		await watcher;
		return 0;
	} catch (error) {
		const message = protocolError ?? (error instanceof Error ? error.message : "The harness failed to start.");
		write({ type: "error", message });
		return 1;
	} finally {
		bridge.close("The run ended.");
		await runtime?.close().catch(() => undefined);
		abort.abort();
		void reader.catch(() => undefined);
	}
}
