import { useCallback, useEffect, useState } from "react";

import type { UnsavedRun } from "@/bindings";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { useStore } from "@/lib/store";
import { unsavedRevision } from "./shared-state";
import { closedTemporaryChats } from "./temporary-lifecycle";
import { unchanged } from "@/lib/unchanged";
import { runtimeProgress } from "./context-notices";

const visibleAnswer = (answer: UnsavedRun) =>
  !closedTemporaryChats.get().has(answer.message.conversationId);

async function pendingAnswers() {
  const before = runtimeProgress.get();
  const pending = (await api.listUnsavedRuns()).filter(visibleAnswer);
  // Only an authoritative successful refresh can retire an unsaved projection.
  // Object identity fences out progress published while the IPC was in flight.
  runtimeProgress.update((current) => {
    const resolved = Object.entries(before).filter(
      ([id, progress]) =>
        progress?.phase === "unsaved" &&
        current[id] === progress &&
        !pending.some((answer) => answer.message.conversationId === id),
    );
    return resolved.length
      ? { ...current, ...Object.fromEntries(resolved.map(([id]) => [id, null])) }
      : current;
  });
  return pending;
}

/** Kept outside individual threads so retained answers survive navigation and webview reloads. */
export function UnsavedAnswers({
  onResolved,
}: {
  onResolved?: (answer: UnsavedRun) => Promise<void>;
}) {
  const [answers, setAnswers] = useState<UnsavedRun[]>([]);
  const [error, setError] = useState<string>();
  const [loadError, setLoadError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const visible = useWindowVisible();
  const revision = useStore(unsavedRevision);
  const refresh = useCallback(async () => {
    setAnswers(await pendingAnswers());
  }, []);

  useEffect(() => {
    let mounted = true;
    const unsubscribeClosed = closedTemporaryChats.subscribe(() =>
      setAnswers((previous) => previous.filter(visibleAnswer)),
    );
    const load = () => {
      void pendingAnswers()
        .then((pending) => {
          if (mounted) {
            setAnswers(unchanged(pending.filter(visibleAnswer)));
            setLoadError(undefined);
          }
        })
        .catch((e: unknown) => {
          if (mounted) setLoadError(errorMessage(e));
        });
    };
    load();
    const timer = visible ? setInterval(load, 1000) : undefined;
    return () => {
      mounted = false;
      clearInterval(timer);
      unsubscribeClosed();
    };
  }, [visible, revision]);

  async function act(action: () => Promise<unknown>) {
    setBusy(true);
    setError(undefined);
    try {
      await action();
      await refresh();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  const failure = error ?? loadError;
  if (answers.length === 0 && !failure) return null;
  return (
    <section
      role="alert"
      className="no-drag absolute inset-x-2 top-9 z-50 max-h-[80vh] overflow-auto rounded-lg border bg-background p-3 shadow-lg"
    >
      {answers.length > 0 && (
        <>
          <p className="text-sm font-medium">Answer not saved</p>
          <p className="text-xs text-muted-foreground">
            Keep the app open. Retry save, or copy the answer before discarding it. Sending another
            message in this conversation is blocked.
          </p>
        </>
      )}
      {answers.map((answer) => {
        const text = answer.message.parts
          .map((p) => (p.type === "text" ? p.text : JSON.stringify(p)))
          .join("\n\n");
        return (
          <div key={answer.runId} className="mt-3 space-y-2">
            <textarea
              aria-label="Unsaved answer"
              readOnly
              value={text}
              className="w-full rounded border bg-background p-2 text-xs"
              rows={4}
            />
            <div className="flex flex-wrap gap-2">
              <Button
                size="sm"
                disabled={busy}
                onClick={() =>
                  void act(async () => {
                    await api.retryRunSave(answer.runId);
                    await onResolved?.(answer);
                  })
                }
              >
                Retry save
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={busy}
                onClick={() => void act(() => navigator.clipboard.writeText(text))}
              >
                Copy answer
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                onClick={() =>
                  void act(async () => {
                    await api.discardRunResult(answer.runId);
                    await onResolved?.(answer);
                  })
                }
              >
                Discard answer
              </Button>
            </div>
          </div>
        );
      })}
      {failure && <p className="mt-2 text-xs text-destructive">{failure}</p>}
    </section>
  );
}
