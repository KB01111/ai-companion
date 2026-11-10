import type {
  AgentEvent,
  AgentEventPayload,
  ApprovalPreview,
  ConversationSummary,
} from "@/bindings";

/** An agent event as the Rust backend sends it. */
export function event(payload: AgentEventPayload, seq = 0, runId = "run1"): AgentEvent {
  return { v: 1, seq, runId, conversationId: "conv1", at: 1_700_000_000_000, payload };
}

/** A whole well-formed run, numbered in order. */
export function run(payloads: AgentEventPayload[], runId = "run1"): AgentEvent[] {
  return payloads.map((payload, i) => event(payload, i, runId));
}

export const writePreview: ApprovalPreview = {
  action: "Create file",
  target: "notes/out.txt",
  params: [
    { label: "Path", value: "notes/out.txt" },
    { label: "Size", value: "21 bytes" },
  ],
  effect: "Creates notes/out.txt in your workspace.",
  diff: {
    unified: "@@ -0,0 +1 @@\n+hello from the model\n",
    added: 1,
    removed: 0,
    isNewFile: true,
    truncated: false,
  },
};

export function conversation(overrides: Partial<ConversationSummary> = {}): ConversationSummary {
  return {
    id: "conv1",
    profileId: "personal",
    title: "New chat",
    provider: "openai",
    model: "gpt-test",
    modelSettings: { temperature: null, maxOutputTokens: null, contextWindow: null },
    workspacePath: null,
    archived: false,
    pinned: false,
    lastMessageAt: 1_700_000_000_000,
    matchedExcerpt: null,
    createdAt: 1_700_000_000_000,
    updatedAt: 1_700_000_000_000,
    ...overrides,
  };
}
