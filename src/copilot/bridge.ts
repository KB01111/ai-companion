/**
 * The seam between the always-loaded runtime and the lazily loaded CopilotKit layer.
 *
 * CopilotKit is a large dependency that is not needed to paint the composer, so it is loaded after
 * first paint (see CopilotLayer). Once it is mounted it registers a `CopilotHandle` here; runs
 * started before that simply go out without interface tools or app context.
 */
import type { FrontendToolOutcome } from "@/bindings";

export const AGENT_ID = "companion";

export interface RunTool {
  name: string;
  description: string;
  /** JSON Schema for the tool's arguments. */
  parameters: Record<string, unknown>;
}

export interface RunContext {
  description: string;
  value: string;
}

export interface CopilotHandle {
  /** Interface tools and app context CopilotKit currently has registered. */
  runExtras(): { tools: RunTool[]; context: RunContext[] };
  /** Run a registered interface tool the model asked for. Never throws. */
  runFrontendTool(
    toolCallId: string,
    name: string,
    args: Record<string, unknown>,
    signal: AbortSignal,
  ): Promise<FrontendToolOutcome>;
}

let handle: CopilotHandle | null = null;

export const copilotBridge = {
  attach(next: CopilotHandle): () => void {
    handle = next;
    return () => {
      if (handle === next) handle = null;
    };
  },
  get ready(): boolean {
    return handle !== null;
  },
  runExtras(): { tools: RunTool[]; context: RunContext[] } {
    return handle?.runExtras() ?? { tools: [], context: [] };
  },
  async runFrontendTool(
    toolCallId: string,
    name: string,
    args: Record<string, unknown>,
    signal: AbortSignal,
  ): Promise<FrontendToolOutcome> {
    if (!handle) {
      return {
        ok: false,
        value: null,
        error: "The app is not ready to run interface actions yet.",
      };
    }
    return handle.runFrontendTool(toolCallId, name, args, signal);
  },
};
