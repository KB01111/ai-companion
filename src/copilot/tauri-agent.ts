/**
 * The Rust agent runtime, exposed as an AG-UI agent.
 *
 * CopilotKit (and anything else that speaks AG-UI) addresses agents through `AbstractAgent`. This
 * subclass is the whole transport: a run turns an AG-UI `RunAgentInput` into a Tauri `start_run`,
 * translates the Rust event stream back into AG-UI events, and, when the model calls an
 * interface tool, executes it through CopilotKit and reports the result to the backend.
 */
import { AbstractAgent, type BaseEvent, type RunAgentInput } from "@ag-ui/client";
import { Observable } from "rxjs";
import { z } from "zod";

import type { StartRunRequest } from "@/bindings";
import { api } from "@/lib/tauri";
import { streamRun } from "@/runtime/rust-run";

import { AgUiTranslator } from "./ag-ui";
import { AGENT_ID, copilotBridge } from "./bridge";

/** What the chat runtime must tell the agent about the turn; carried in `forwardedProps`. */
const turnSchema = z.object({
  conversationId: z.string().min(1),
  userMessageId: z.string().min(1),
  parentId: z.string().nullable(),
  assistantMessageId: z.string().min(1),
});

function userText(input: RunAgentInput): string {
  for (let i = input.messages.length - 1; i >= 0; i--) {
    const message = input.messages[i];
    if (message?.role !== "user") continue;
    const content: unknown = message.content;
    if (typeof content === "string") return content;
    if (Array.isArray(content)) {
      return content
        .map((part: unknown) =>
          typeof part === "object" && part !== null && "text" in part ? String(part.text) : "",
        )
        .join("\n\n");
    }
  }
  return "";
}

export function buildStartRunRequest(input: RunAgentInput): StartRunRequest {
  const turn = turnSchema.parse(input.forwardedProps);
  return {
    runId: input.runId,
    conversationId: turn.conversationId,
    userMessage: { id: turn.userMessageId, parentId: turn.parentId, text: userText(input) },
    assistantMessageId: turn.assistantMessageId,
    frontendTools: input.tools.map((t) => ({
      name: t.name,
      description: t.description,
      parameters: t.parameters as never,
    })),
    context: input.context.map((c) => ({ description: c.description, value: c.value })),
  };
}

export class TauriAgent extends AbstractAgent {
  constructor() {
    super({
      agentId: AGENT_ID,
      description: "AI Companion's native agent runtime (Rust, powered by Rig).",
    });
  }

  /**
   * Run as an async stream of AG-UI events. Aborting `signal`, or abandoning the iteration,
   * cancels the backend run.
   */
  async *stream(input: RunAgentInput, signal?: AbortSignal): AsyncGenerator<BaseEvent, void> {
    const translator = new AgUiTranslator(input.threadId, input.runId);
    const request = buildStartRunRequest(input);
    const interfaceTools = new AbortController();
    signal?.addEventListener("abort", () => interfaceTools.abort(), { once: true });
    try {
      for await (const event of streamRun(request, signal)) {
        if (event.payload.type === "tool.frontend_call") {
          // Run in the background: events must keep flowing while the UI performs the action.
          const { toolCallId, toolName, args } = event.payload;
          void this.runInterfaceTool(
            input.runId,
            toolCallId,
            toolName,
            args,
            interfaceTools.signal,
          );
        }
        for (const out of translator.translate(event)) yield out;
      }
    } finally {
      interfaceTools.abort();
    }
  }

  /** The AG-UI contract: an Observable of events. Unsubscribing cancels the run. */
  run(input: RunAgentInput): Observable<BaseEvent> {
    return new Observable<BaseEvent>((subscriber) => {
      const abort = new AbortController();
      void (async () => {
        try {
          for await (const event of this.stream(input, abort.signal)) subscriber.next(event);
          subscriber.complete();
        } catch (error) {
          subscriber.error(error);
        }
      })();
      return () => abort.abort();
    });
  }

  private async runInterfaceTool(
    runId: string,
    toolCallId: string,
    name: string,
    args: unknown,
    signal: AbortSignal,
  ): Promise<void> {
    const parsed =
      typeof args === "object" && args !== null ? (args as Record<string, unknown>) : {};
    const outcome = await copilotBridge.runFrontendTool(toolCallId, name, parsed, signal);
    try {
      await api.submitFrontendToolResult(runId, toolCallId, outcome);
    } catch (error) {
      // The run may have ended or been cancelled meanwhile; nothing is waiting for the answer.
      console.warn("could not deliver interface tool result", error);
    }
  }
}

let instance: TauriAgent | null = null;

/** The single agent instance, shared by the chat runtime and the CopilotKit provider. */
export function getAgent(): TauriAgent {
  instance ??= new TauriAgent();
  return instance;
}
