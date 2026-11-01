/** Connects local interface actions and context to the AG-UI runtime. */
import type { FrontendToolOutcome } from "@/bindings";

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
  /** Registered local interface tools and app context. */
  runExtras(): { tools: RunTool[]; context: RunContext[] };
  /** Run a registered interface tool the model asked for. Never throws. */
  runFrontendTool(
    toolCallId: string,
    name: string,
    args: unknown,
    signal: AbortSignal,
  ): Promise<FrontendToolOutcome>;
}

let handle: CopilotHandle | null = null;
let activeConversationId: string | undefined;

export const copilotBridge = {
  attach(next: CopilotHandle, conversationId: string | undefined): () => void {
    handle = next;
    activeConversationId = conversationId;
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
    args: unknown,
    signal: AbortSignal,
    conversationId: string,
  ): Promise<FrontendToolOutcome> {
    if (!handle) {
      return {
        ok: false,
        value: null,
        error: "The app is not ready to run interface actions yet.",
      };
    }
    if (conversationId !== activeConversationId) {
      return {
        ok: false,
        value: null,
        error: "The active conversation changed. The interface action was not performed.",
      };
    }
    return handle.runFrontendTool(toolCallId, name, args, signal);
  },
};
