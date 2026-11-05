import type { Message } from "@earendil-works/pi-ai";

import type { MessagePart } from "@/bindings";

type ToolCallPart = Extract<MessagePart, { type: "tool-call" }>;

function resultText(content: unknown): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .map((block: { type?: string; text?: string }) =>
      block.type === "text" ? (block.text ?? "") : "",
    )
    .join("\n");
}

/**
 * The message parts a Pi transcript already holds for the current run, in the shape Rust records.
 *
 * A revived run starts from these so its next model turn sees the same assistant turns and tool
 * results the interrupted one had. Only the run's own turns are converted: the chat history before
 * the user's message is rebuilt by Rust from its own database, never from Pi.
 */
export function seedPartsFromMessages(messages: readonly Message[]): MessagePart[] {
  const parts: MessagePart[] = [];
  const calls = new Map<string, ToolCallPart>();
  let started = false;
  for (const message of messages) {
    if (message.role === "user") {
      started = true;
      continue;
    }
    if (!started) continue;
    if (message.role === "assistant") {
      for (const block of message.content) {
        if (block.type === "text") {
          if (block.text.trim()) parts.push({ type: "text", text: block.text });
        } else if (block.type === "toolCall") {
          const part: ToolCallPart = {
            type: "tool-call",
            toolCallId: block.id,
            toolName: block.name,
            args: block.arguments as ToolCallPart["args"],
            argsText: JSON.stringify(block.arguments),
          };
          calls.set(block.id, part);
          parts.push(part);
        }
      }
    } else if (message.role === "toolResult") {
      const call = calls.get(message.toolCallId);
      if (call) {
        call.result = resultText(message.content);
        call.isError = message.isError;
      }
    }
  }
  return parts;
}
