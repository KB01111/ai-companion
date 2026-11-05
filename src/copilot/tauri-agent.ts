/** Native Rust transport emitting the AG-UI wire protocol as an async stream. */
import type { BaseEvent, RunAgentInput } from "./protocol";
import { z } from "zod";

import type { StartRunRequest } from "@/bindings";
import { api } from "@/lib/tauri";
import { settingsStore } from "@/features/settings/settings-store";
import { resolveHarness } from "@/runtime/harness/registry";

import { AgUiTranslator } from "./ag-ui";
import { copilotBridge } from "./bridge";

/** What the chat runtime must tell the agent about the turn; carried in `forwardedProps`. */
const turnSchema = z.object({
  conversationId: z.string().min(1),
  userMessageId: z.string().min(1),
  parentId: z.string().nullable(),
  assistantMessageId: z.string().min(1),
  parts: z
    .array(
      z.discriminatedUnion("type", [
        z.object({ type: z.literal("text"), text: z.string().max(200000) }),
        z.object({ type: z.literal("asset"), assetId: z.string().min(1).max(80) }),
      ]),
    )
    .max(16)
    .optional(),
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
    userMessage: {
      id: turn.userMessageId,
      parentId: turn.parentId,
      text: userText(input),
      ...(turn.parts ? { parts: turn.parts } : {}),
    },
    assistantMessageId: turn.assistantMessageId,
    frontendTools: input.tools.map((t) => ({
      name: t.name,
      description: t.description,
      parameters: t.parameters as never,
    })),
    context: input.context.map((c) => ({ description: c.description, value: c.value })),
  };
}

export class TauriAgent {
  /**
   * Run as an async stream of AG-UI events. Aborting `signal`, or abandoning the iteration,
   * cancels the backend run.
   */
  async *stream(input: RunAgentInput, signal?: AbortSignal): AsyncGenerator<BaseEvent, void> {
    const translator = new AgUiTranslator(input.threadId, input.runId);
    const request = buildStartRunRequest(input);
    const interfaceTools = new AbortController();
    const cancelInterfaceTools = () => interfaceTools.abort();
    if (signal?.aborted) cancelInterfaceTools();
    signal?.addEventListener("abort", cancelInterfaceTools, { once: true });
    try {
      const { transport } = resolveHarness(settingsStore.get().agentHarness);
      for await (const event of transport.run(request, signal)) {
        if (event.payload.type === "tool.frontend_call") {
          // Run in the background: events must keep flowing while the UI performs the action.
          const { toolCallId, toolName, args } = event.payload;
          void this.runInterfaceTool(
            input.runId,
            toolCallId,
            toolName,
            args,
            interfaceTools.signal,
            request.conversationId,
          );
        }
        for (const out of translator.translate(event)) yield out;
      }
    } finally {
      signal?.removeEventListener("abort", cancelInterfaceTools);
      interfaceTools.abort();
    }
  }

  private async runInterfaceTool(
    runId: string,
    toolCallId: string,
    name: string,
    args: unknown,
    signal: AbortSignal,
    conversationId: string,
  ): Promise<void> {
    const outcome = await copilotBridge.runFrontendTool(
      toolCallId,
      name,
      args,
      signal,
      conversationId,
    );
    try {
      await api.submitFrontendToolResult(runId, toolCallId, outcome);
    } catch (error) {
      // The run may have ended or been cancelled meanwhile; nothing is waiting for the answer.
      console.warn("could not deliver interface tool result", error);
    }
  }
}

let instance: TauriAgent | null = null;

/** The single native transport instance used by the chat runtime. */
export function getAgent(): TauriAgent {
  instance ??= new TauriAgent();
  return instance;
}
