import type { RunContext, RunTool } from "./bridge";

/** AG-UI wire envelope. Custom events retain their named companion payloads. */
export interface BaseEvent {
  type: string;
  [key: string]: unknown;
}

/** The AG-UI run fields used by the local Tauri transport. */
export interface RunAgentInput {
  threadId: string;
  runId: string;
  state: unknown;
  messages: { id: string; role: string; content?: string | { type: string; text?: string }[] }[];
  tools: RunTool[];
  context: RunContext[];
  forwardedProps: unknown;
}
