import { useMemo, type ReactNode } from "react";
import {
  AssistantRuntimeProvider,
  useAuiState,
  useExternalStoreRuntime,
  type ThreadMessageLike,
} from "@assistant-ui/react";
import { useConversationRun } from "./conversation-run";
import { fromBackendParts } from "./run-content";
import { statusOf } from "./thread-adapters";
import { ConversationRunContext, useDisplayedConversationRun } from "./conversation-run-context";

export function ConversationRunProvider({ children }: { children: ReactNode }) {
  const id = useAuiState((s) => s.threadListItem.remoteId);
  const run = useConversationRun(id);
  return <ConversationRunContext.Provider value={run}>{children}</ConversationRunContext.Provider>;
}

/** Only messages enter the display runtime. The owner's runtime and original composer stay mounted. */
export function PassiveMessages({ children }: { children: ReactNode }) {
  const run = useDisplayedConversationRun();
  const original = useAuiState((s) => s.thread.messages);
  const snapshot = run?.snapshot;
  const messages = useMemo<readonly ThreadMessageLike[]>(() => {
    if (!snapshot) return original;
    const terminal = snapshot.terminal;
    const assistant: ThreadMessageLike = {
      id: snapshot.assistantMessageId,
      role: "assistant",
      content: fromBackendParts(snapshot.parts),
      status: !terminal
        ? { type: "running" }
        : statusOf({
            status:
              terminal.type === "run.completed"
                ? "complete"
                : terminal.type === "run.cancelled"
                  ? "incomplete"
                  : "error",
            stopReason:
              terminal.type === "run.completed"
                ? terminal.finishReason
                : terminal.type === "run.cancelled"
                  ? "cancelled"
                  : "error",
            error:
              terminal.type === "run.failed" || terminal.type === "run.unsaved"
                ? terminal.message
                : null,
          }),
      metadata: {
        custom: { provider: snapshot.provider, model: snapshot.model, usage: snapshot.usage },
      },
    };
    const index = original.findIndex((message) => message.id === snapshot.assistantMessageId);
    if (index < 0) return [...original, assistant];
    return original.map((message, i) => (i === index ? assistant : message));
  }, [original, snapshot]);
  const runtime = useExternalStoreRuntime({
    messages,
    convertMessage: (message) => message,
    isRunning: run?.isBusy ?? false,
    isDisabled: true,
    onNew: async () => {},
    unstable_persistsHistory: true,
  });
  return run?.isRemoteOwner && snapshot ? (
    <AssistantRuntimeProvider runtime={runtime}>{children}</AssistantRuntimeProvider>
  ) : (
    children
  );
}
