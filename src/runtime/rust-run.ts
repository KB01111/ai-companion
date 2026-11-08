import { Channel } from "@tauri-apps/api/core";

import type { AgentEvent, StartRunRequest } from "@/bindings";
import { api } from "@/lib/tauri";
import { contextNotices, runtimeProgress } from "./context-notices";
import { localRunIds } from "./conversation-run";
import { closedTemporaryChats } from "./temporary-lifecycle";

export function isTerminal(event: AgentEvent): boolean {
  const type = event.payload.type;
  return (
    type === "run.completed" ||
    type === "run.cancelled" ||
    type === "run.failed" ||
    type === "run.unsaved"
  );
}

/** After Stop, how long to wait for the backend to confirm before giving up on its stream. */
export const CANCEL_GRACE_MS = 10_000;

/**
 * Start a run on the Rust agent runtime and expose its events as an async iterable.
 *
 * * Events arrive over a Tauri `Channel` and are queued, so a slow consumer never loses any.
 * * Aborting the signal cancels the run immediately. Cancellation is addressed by `request.runId`
 *   (chosen here, not by the backend), so Stop works even before `start_run` has returned. The
 *   backend confirms with a terminal event; if that never comes (a fault on its side), the stream
 *   ends after `CANCEL_GRACE_MS` so the UI is never left waiting on a Stop.
 * * Leaving the loop early also cancels the run, so no provider stream is orphaned.
 * * Events that arrive after the run ended are dropped, never delivered to a later consumer.
 */
export async function* streamRun(
  request: StartRunRequest,
  signal?: AbortSignal,
  /**
   * How the run is started on the backend. The default is the Rust rig runtime; a harness that
   * drives the loop itself starts its own run on the same channel, so queueing, cancellation and
   * the terminal-event contract above stay identical for every harness.
   */
  begin: (channel: Channel<AgentEvent>) => Promise<unknown> = (channel) =>
    api.startRun(request, channel),
): AsyncGenerator<AgentEvent, void> {
  if (closedTemporaryChats.get().has(request.conversationId)) return;
  const queue: AgentEvent[] = [];
  let wake: (() => void) | undefined;
  let closed = false;
  let sawTerminal = false;
  let abandoned = false;
  let graceTimer: ReturnType<typeof setTimeout> | undefined;
  let failure: unknown;
  const unsubscribeClosed = closedTemporaryChats.subscribe(() => {
    if (closedTemporaryChats.get().has(request.conversationId)) {
      closed = true;
      abandoned = true;
      queue.length = 0;
      wake?.();
    }
  });

  const channel = new Channel<AgentEvent>();
  localRunIds.update((ids) => new Set([...ids, request.runId]));
  channel.onmessage = (event) => {
    if (closed) return;
    if (event.payload.type === "run.started")
      runtimeProgress.update((all) => ({ ...all, [event.conversationId]: null }));
    if (event.payload.type === "runtime.updated") {
      const progress = event.payload.runtime;
      runtimeProgress.update((all) => ({ ...all, [event.conversationId]: progress }));
    }
    if (event.payload.type === "context.updated") {
      const notice = event.payload;
      contextNotices.update((all) => ({ ...all, [event.conversationId]: notice }));
    }
    queue.push(event);
    wake?.();
  };

  const cancel = () => {
    void api.cancelRun(request.runId).catch(() => undefined);
  };
  const onAbort = () => {
    cancel();
    graceTimer = setTimeout(() => {
      abandoned = true;
      wake?.();
    }, CANCEL_GRACE_MS);
  };
  signal?.addEventListener("abort", onAbort, { once: true });
  if (signal?.aborted) onAbort();

  const started = begin(channel).catch((error: unknown) => {
    failure = error;
    wake?.();
  });

  try {
    for (;;) {
      if (closedTemporaryChats.get().has(request.conversationId)) return;
      const next = queue.shift();
      if (next) {
        if (isTerminal(next)) sawTerminal = true;
        yield next;
        if (sawTerminal) return;
        continue;
      }
      if (failure !== undefined)
        throw failure instanceof Error ? failure : new Error("The run could not be started.");
      if (abandoned) return;
      await new Promise<void>((resolve) => {
        wake = resolve;
        // A message may have landed between the checks above and installing the waker.
        if (queue.length > 0 || failure !== undefined || abandoned) resolve();
      });
    }
  } finally {
    closed = true;
    queue.length = 0;
    unsubscribeClosed();
    clearTimeout(graceTimer);
    channel.onmessage = () => undefined;
    signal?.removeEventListener("abort", onAbort);
    // Already requested if the signal fired; asking twice would only be noise.
    if (!sawTerminal && !signal?.aborted) cancel();
    await started;
    localRunIds.update((ids) => {
      const next = new Set(ids);
      next.delete(request.runId);
      return next;
    });
  }
}
