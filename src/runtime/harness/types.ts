import type { AgentEvent, AgentHarness, StartRunRequest } from "@/bindings";

/** What a harness can do. The UI reads this instead of hard-coding per-harness knowledge. */
interface HarnessCapabilities {
  /** Run state is checkpointed, so an interrupted turn can resume instead of being lost. */
  durable: boolean;
  /** Runs inside the webview (as opposed to the Rust process). */
  inWebview: boolean;
}

/**
 * One agent harness, seen from the chat runtime.
 *
 * The contract that keeps every harness in sync with the Rust side:
 *
 * * A transport emits the same versioned `AgentEvent` protocol the Rust "rig" runtime emits
 *   (`run.started` … terminal event, per-run `seq`, terminal events carry the authoritative parts).
 *   Everything downstream (AG-UI translation, approvals, graphics, notifications) consumes only
 *   that protocol, so none of it knows which harness is running.
 * * Rust stays the owner of history, API keys, tool execution, approvals and the sandbox. A
 *   harness that orchestrates in the webview reaches those only through Rust commands; it never
 *   holds keys or runs tools itself, and its final turn must be persisted by Rust.
 * * Aborting the signal, or abandoning the iteration, cancels the run.
 */
export interface HarnessTransport {
  readonly id: AgentHarness | "prime";
  readonly label: string;
  readonly capabilities: HarnessCapabilities;
  run(request: StartRunRequest, signal?: AbortSignal): AsyncGenerator<AgentEvent, void>;
}

/** Why a run did not use the harness the user chose. */
export type HarnessResolution = {
  transport: HarnessTransport;
  /** The harness the user selected. */
  requested: AgentHarness;
  /** True when `requested` has no transport yet and the run fell back to the Rust rig runtime. */
  fellBack: boolean;
};
