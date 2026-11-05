/**
 * assistant-ui's `ChatModelAdapter` for the native agent runtime.
 *
 * assistant-ui owns the conversation tree (branching, editing, regenerating); the Rust runtime
 * owns history, tools, approvals and persistence. Each run therefore sends only the *new* user
 * message and its parent: the backend rebuilds the rest from its own database, so a stale or
 * forged client-side history can never reach the model.
 *
 * `ChatModelAdapter` streams *cumulative* content, not deltas. `RunContent` keeps the full part
 * list and this adapter yields a snapshot at most once per frame while text is streaming.
 */
import type { RunAgentInput } from "@/copilot/protocol";
import type { ChatModelAdapter, ChatModelRunResult, ThreadMessage } from "@assistant-ui/react";

import { getAgent } from "@/copilot/tauri-agent";
import { getConversation } from "@/features/conversations/conversation-store";
import { applyVisualEvent, setAgentVisual } from "@/graphics/agent-state";
import { newId } from "@/lib/ids";
import { errorMessage } from "@/lib/tauri";

import { copilotBridge } from "@/copilot/bridge";
import { awaitApproval, forgetTools, markFailed, markRunning } from "./approvals-store";
import { RunContent } from "./run-content";
import { resolveConversationId } from "./thread-adapters";
import { closedTemporaryChats } from "./temporary-lifecycle";
import { canonicalParent } from "./paged-history";

/** Minimum time between content snapshots while text streams (about two frames). */
const FRAME_MS = 32;

function textOf(message: ThreadMessage): string {
  return message.content
    .map((part) => (part.type === "text" ? part.text : ""))
    .filter(Boolean)
    .join("\n\n");
}

type Status = NonNullable<ChatModelRunResult["status"]>;

function statusFor(final: RunContent["final"], aborted: boolean): Status {
  if (!final) {
    return aborted
      ? { type: "incomplete", reason: "cancelled" }
      : {
          type: "incomplete",
          reason: "error",
          error: "The connection to the assistant ended unexpectedly.",
        };
  }
  switch (final.outcome) {
    case "cancelled":
      return { type: "incomplete", reason: "cancelled" };
    case "failed":
      return {
        type: "incomplete",
        reason: "error",
        error: final.error?.message ?? "The run failed.",
      };
    case "completed":
      switch (final.finishReason) {
        case "length":
          return { type: "incomplete", reason: "length" };
        case "content_filter":
          return { type: "incomplete", reason: "content-filter" };
        case "max_steps":
          return { type: "incomplete", reason: "other" };
        default:
          return { type: "complete", reason: "stop" };
      }
  }
}

const sleep = (ms: number) =>
  new Promise<"tick">((resolve) => setTimeout(() => resolve("tick"), ms));

export const tauriChatModel: ChatModelAdapter = {
  async *run({ messages, abortSignal, unstable_threadId, unstable_assistantMessageId }) {
    const conversationId = resolveConversationId(unstable_threadId);
    const last = messages[messages.length - 1];
    if (!conversationId) throw new Error("The conversation has not been created yet.");
    if (last?.role !== "user") throw new Error("There is no user message to answer.");

    const parentId = canonicalParent(
      conversationId,
      messages.length >= 2 ? (messages[messages.length - 2]?.id ?? null) : null,
    );
    const extras = copilotBridge.runExtras();
    const conversation = getConversation(conversationId);
    const assistantMessageId = unstable_assistantMessageId ?? newId();
    const assets = [...last.content, ...last.attachments.flatMap((a) => a.content)].flatMap((p) => {
      if (p.type !== "data" || p.name !== "helios-content") return [];
      const data = p.data as { type?: string; asset?: { id?: unknown } } | null;
      return data?.type === "asset" && typeof data.asset?.id === "string" ? [data.asset.id] : [];
    });
    const input: RunAgentInput = {
      threadId: conversationId,
      runId: newId(),
      state: {},
      messages: [{ id: last.id, role: "user", content: textOf(last) }],
      tools: extras.tools,
      context: extras.context,
      forwardedProps: {
        conversationId,
        userMessageId: last.id,
        parentId,
        assistantMessageId,
        ...(assets.length
          ? {
              parts: [
                ...(textOf(last).trim() ? [{ type: "text", text: textOf(last) }] : []),
                ...Array.from(new Set(assets)).map((assetId) => ({ type: "asset", assetId })),
              ],
            }
          : {}),
      },
    };

    const custom = { provider: conversation?.provider ?? null, model: conversation?.model ?? null };
    const content = new RunContent({
      onApproval: (approval) => awaitApproval(approval, assistantMessageId),
      onToolStarted: (id) => markRunning(id, assistantMessageId),
      onToolFailed: (failure) => markFailed(failure, assistantMessageId),
    });
    const snapshot = (): ChatModelRunResult => ({
      content: (closedTemporaryChats.get().has(conversationId)
        ? []
        : content.snapshot()) as ChatModelRunResult["content"],
      metadata: { custom: { ...custom, usage: content.usage ?? null } },
    });

    const events = getAgent().stream(input, abortSignal);
    try {
      let dirty = false;
      let lastYield = 0;
      let next = events.next();
      for (;;) {
        if (closedTemporaryChats.get().has(conversationId)) return;
        const wait = dirty ? Math.max(0, FRAME_MS - (performance.now() - lastYield)) : null;
        const settled = await (wait === null ? next : Promise.race([next, sleep(wait)]));
        if (settled === "tick") {
          yield snapshot();
          dirty = false;
          lastYield = performance.now();
          continue;
        }
        if (settled.done) break;
        next = events.next();
        // The background reacts to what the backend actually reports, nothing else.
        applyVisualEvent(settled.value);
        if (content.apply(settled.value)) dirty = true;
        if (dirty && performance.now() - lastYield >= FRAME_MS) {
          yield snapshot();
          dirty = false;
          lastYield = performance.now();
        }
      }
    } catch (error) {
      if (closedTemporaryChats.get().has(conversationId)) return;
      // A run that could not start (no key, no model) or a broken connection: keep whatever
      // arrived and show the reason on the message instead of throwing it away.
      setAgentVisual(
        abortSignal.aborted ? "idle" : "error",
        abortSignal.aborted ? undefined : 6000,
      );
      yield {
        content: content.snapshot() as ChatModelRunResult["content"],
        status: { type: "incomplete", reason: "error", error: errorMessage(error) },
        metadata: { custom },
      };
      return;
    } finally {
      await events.return(undefined);
    }

    // Prefer the backend's final content: it is authoritative (nothing dropped, nothing doubled).
    forgetTools(content.toolCallIds(), assistantMessageId);
    if (abortSignal.aborted) setAgentVisual("idle");
    yield {
      content: content.reconciled() as ChatModelRunResult["content"],
      status: statusFor(content.final, abortSignal.aborted),
      metadata: { custom: { ...custom, usage: content.usage ?? null } },
    };
  },
};
