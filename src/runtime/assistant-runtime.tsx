/**
 * Mounts assistant-ui's runtime on the native backend.
 *
 * `useLocalRuntime` + a custom `ChatModelAdapter` handles one thread; `useRemoteThreadListRuntime`
 * layers multiple conversations on top, backed by SQLite through the thread-list adapter.
 */
import {
  AssistantRuntimeProvider,
  useAui,
  useLocalRuntime,
  useRemoteThreadListRuntime,
  type RemoteThreadListAdapter,
} from "@assistant-ui/react";
import { useLayoutEffect, useMemo, useRef, type ReactNode } from "react";

import { loadPagedHistory } from "./paged-history";
import { createAssetAdapter } from "./asset-attachments";

import { tauriChatModel } from "./tauri-adapter";
import {
  createHistoryAdapter,
  resolveConversationId,
  threadListAdapter,
  toRepository,
} from "./thread-adapters";
import { UnsavedAnswers } from "./UnsavedAnswers";
import { SharedRuntimeSync } from "./SharedRuntimeSync";
import { CapabilityJobs } from "./CapabilityJobs";
import { ScheduledWork } from "./ScheduledWork";

/** Per-thread adapters. The thread id is resolved lazily so it follows thread switches. */
function useThreadAdapters() {
  const aui = useAui();
  return useMemo(
    () => ({
      history: createHistoryAdapter(() => aui.threadListItem().getState().remoteId),
      attachments: createAssetAdapter(
        async () =>
          aui.threadListItem().getState().remoteId ??
          (await aui.threadListItem().initialize()).remoteId,
      ),
    }),
    [aui],
  );
}

// The adapter reference must be stable: replacing it reloads the thread list.
const adapter: RemoteThreadListAdapter = {
  ...threadListAdapter,
  unstable_useAdapters: useThreadAdapters,
};

function useThreadRuntime() {
  return useLocalRuntime(tauriChatModel);
}

export interface AssistantRuntimeProps {
  children: ReactNode;
  /** The conversation to show; `undefined` starts a new one. */
  threadId: string | undefined;
  onThreadIdChange: (threadId: string | undefined) => void;
}

export function AssistantRuntime({ children, threadId, onThreadIdChange }: AssistantRuntimeProps) {
  const currentThread = useRef(threadId);
  useLayoutEffect(() => {
    currentThread.current = threadId;
  }, [threadId]);
  const runtime = useRemoteThreadListRuntime({
    runtimeHook: useThreadRuntime,
    adapter,
    threadId,
    onThreadIdChange,
  });
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <SharedRuntimeSync runtime={runtime} />
      <CapabilityJobs />
      <ScheduledWork />
      {children}
      <UnsavedAnswers
        onResolved={async (answer) => {
          const id = answer.message.conversationId;
          if (resolveConversationId(currentThread.current) !== id) return;
          const snapshot = await loadPagedHistory(id);
          if (
            resolveConversationId(currentThread.current) === id &&
            !runtime.thread.getState().isRunning
          ) {
            runtime.thread.import(toRepository(snapshot));
          }
        }}
      />
    </AssistantRuntimeProvider>
  );
}
