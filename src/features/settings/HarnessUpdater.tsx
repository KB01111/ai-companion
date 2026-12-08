import { useCallback, useEffect, useState } from "react";

import type { HarnessInstallState, HarnessStatus, HarnessUpdate } from "@/bindings";
import { Button } from "@/components/ui/button";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

const POLL_MS = 750;

const IDLE: HarnessInstallState = { phase: "idle", message: "", commit: null, error: null };

const RUNNING = new Set<HarnessInstallState["phase"]>([
  "checking",
  "downloading",
  "unpacking",
  "preparing",
  "building",
  "staging",
  "verifying",
]);

function isInstalling(state: HarnessInstallState): boolean {
  return RUNNING.has(state.phase);
}

/**
 * One-click update of the Helios harness from GitHub: downloads the newest commit of
 * KB01111/helios-piharness, builds it on this computer and switches to it. The previous harness
 * stays in use until the new one starts successfully.
 */
export function HarnessUpdater({
  harness,
  onInstalled,
}: {
  harness: HarnessStatus | null;
  /** Called after a successful install so the status line is read again. */
  onInstalled: () => void;
}) {
  const [state, setState] = useState<HarnessInstallState>(IDLE);
  const [update, setUpdate] = useState<HarnessUpdate | null>(null);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const installing = starting || isInstalling(state);

  const fetchUpdate = useCallback(() => {
    api
      .checkHarnessUpdate()
      .then((next) => {
        setCheckError(null);
        setUpdate(next);
      })
      .catch((error: unknown) => {
        setUpdate(null);
        setCheckError(errorMessage(error));
      });
  }, []);

  // Pick up an install that is already running (the page was closed and reopened), and look for news.
  useEffect(() => {
    let current = true;
    api
      .getHarnessInstallState()
      .then((next) => {
        if (current) setState(next);
      })
      .catch(() => undefined);
    fetchUpdate();
    return () => {
      current = false;
    };
  }, [fetchUpdate]);

  const running = isInstalling(state);
  useEffect(() => {
    if (!running) return;
    let current = true;
    const timer = setInterval(() => {
      api
        .getHarnessInstallState()
        .then((next) => {
          if (!current) return;
          setState(next);
          if (!isInstalling(next) && next.phase === "done") {
            onInstalled();
            fetchUpdate();
          }
        })
        .catch(() => undefined);
    }, POLL_MS);
    return () => {
      current = false;
      clearInterval(timer);
    };
  }, [running, onInstalled, fetchUpdate]);

  const start = (force: boolean) => {
    setStarting(true);
    api
      .installHarnessRuntime(force)
      .then(() =>
        // The install is running from here on. If this first read fails, the page still follows it, so Cancel and
        // the progress line stay available instead of offering a second install that would be refused.
        api
          .getHarnessInstallState()
          .then(setState, () => setState({ ...IDLE, phase: "checking", message: "Starting…" })),
      )
      .catch((error: unknown) => notify("error", errorMessage(error)))
      .finally(() => setStarting(false));
  };

  const downloaded = harness?.source === "downloaded";
  const upToDate = update?.upToDate === true && downloaded;
  const label = downloaded ? "Update to the latest" : "Download and build the latest";

  return (
    <div className="space-y-2" data-testid="harness-updater">
      <p className="text-foreground">
        Main harness: <span className="font-medium">KB01111/helios-piharness</span> on GitHub.
        {update && (
          <>
            {" "}
            Latest commit <code>{update.latest}</code>
            {downloaded && harness?.commit ? (
              <>
                , in use <code>{harness.commit}</code>.
              </>
            ) : (
              "."
            )}
          </>
        )}
        {checkError && (
          <>
            {" "}
            Could not check GitHub: {checkError}{" "}
            <button type="button" className="underline hover:text-foreground" onClick={fetchUpdate}>
              Retry
            </button>
          </>
        )}
      </p>
      {installing ? (
        <div className="flex flex-wrap items-center gap-2">
          <p role="status" aria-live="polite" className="min-w-0 flex-1">
            {state.message || "Starting…"}
          </p>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => void api.cancelHarnessInstall()}
          >
            Cancel
          </Button>
        </div>
      ) : (
        <div className="flex flex-wrap items-center gap-2">
          {upToDate ? (
            <>
              <p role="status" className="min-w-0 flex-1">
                The harness is up to date with GitHub.
              </p>
              <Button type="button" variant="outline" size="sm" onClick={() => start(true)}>
                Rebuild
              </Button>
            </>
          ) : (
            <Button type="button" size="sm" onClick={() => start(false)}>
              {label}
            </Button>
          )}
        </div>
      )}
      {!installing && state.phase === "done" && state.message && (
        <p role="status">{state.message}</p>
      )}
      {!installing && state.phase === "cancelled" && <p role="status">{state.message}</p>}
      {!installing && state.phase === "failed" && (
        <p role="alert" className="text-destructive">
          {state.error ?? state.message}
        </p>
      )}
      <p>
        Everything is downloaded and built on this computer, with nothing else to install. The
        harness you have now keeps running until the new one has started successfully.
      </p>
    </div>
  );
}
