import { CheckCircleIcon as CheckCircle2 } from "@phosphor-icons/react/dist/csr/CheckCircle";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { useEffect, useState } from "react";

import type { AccountProxyAction, AccountProxyStatus, AccountService } from "@/bindings";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";

import { refreshProviders } from "./providers-store";

/** `kind` is the name CLIProxyAPI gives the service in its saved sign-ins. */
const SERVICES: { id: AccountService; label: string; kind: string }[] = [
  { id: "chatgpt", label: "ChatGPT", kind: "codex" },
  { id: "claude", label: "Claude", kind: "claude" },
  { id: "grok", label: "Grok", kind: "xai" },
  { id: "meta", label: "Meta AI", kind: "meta" },
];

type Busy = "setUp" | "start" | "stop" | "remove" | AccountService | null;

/**
 * The optional one-click path for the Accounts provider: this app downloads a pinned CLIProxyAPI,
 * runs it on this PC only, and opens its sign-in for each account. Hidden where there is no
 * pinned build, which leaves the manual steps.
 */
export function ManagedAccounts() {
  const [status, setStatus] = useState<AccountProxyStatus | null>(null);
  const [busy, setBusy] = useState<Busy>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);

  useEffect(() => {
    let live = true;
    void api
      .accountProxyStatus()
      .then((s) => live && setStatus(s))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, []);

  if (!status?.supported) return null;

  async function run(kind: NonNullable<Busy>, action: AccountProxyAction, done: string | null) {
    setBusy(kind);
    setError(null);
    setNote(null);
    setConfirmRemove(false);
    try {
      setStatus(await api.accountProxyAction(action));
      setNote(done);
      await refreshProviders();
    } catch (e) {
      setError(errorMessage(e));
      await api
        .accountProxyStatus()
        .then(setStatus)
        .catch(() => undefined);
    } finally {
      setBusy(null);
    }
  }

  const megabytes = Math.round(status.downloadBytes / 1_000_000);
  const spinner = (kind: NonNullable<Busy>) =>
    busy === kind && <Loader2 className="animate-spin" />;

  return (
    <div
      className="space-y-2 rounded-lg border p-3"
      role="group"
      aria-label="Managed account server"
    >
      {!status.configured ? (
        <>
          <p className="text-xs text-muted-foreground">
            This app can install and run CLIProxyAPI for you. It downloads version {status.version}{" "}
            ({megabytes} MB) from the project&apos;s GitHub release, checks it against the checksum
            built into this app, and runs it so only this PC can reach it. Nothing is downloaded
            until you choose this.
          </p>
          <Button
            size="sm"
            disabled={busy !== null}
            onClick={() =>
              void run(
                "setUp",
                { type: "setUp" },
                "Installed and running. Sign in to an account below.",
              )
            }
          >
            {spinner("setUp")} {busy === "setUp" ? "Setting up…" : "Set up for me"}
          </Button>
        </>
      ) : (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="text-xs">
              <span className={status.running ? "text-success" : "text-muted-foreground"}>
                {status.running ? "Running on this PC" : "Stopped"}
              </span>
              <span className="text-muted-foreground"> · CLIProxyAPI {status.version}</span>
            </p>
            <div className="flex gap-2">
              {status.running ? (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy !== null}
                  onClick={() => void run("stop", { type: "stop" }, null)}
                >
                  {spinner("stop")} Stop
                </Button>
              ) : (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy !== null}
                  onClick={() =>
                    void run("start", { type: status.installed ? "start" : "setUp" }, null)
                  }
                >
                  {spinner("start")} Start
                </Button>
              )}
              <Button
                size="sm"
                variant="ghost"
                className="text-muted-foreground hover:text-destructive"
                disabled={busy !== null}
                onClick={() =>
                  confirmRemove
                    ? void run("remove", { type: "remove" }, "Removed.")
                    : setConfirmRemove(true)
                }
              >
                {spinner("remove")} {confirmRemove ? "Confirm remove" : "Remove"}
              </Button>
            </div>
          </div>
          {confirmRemove && (
            <p role="status" className="text-xs text-muted-foreground">
              This deletes the server, its settings and every account sign-in saved in it.
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            {SERVICES.map((service) => {
              const signedIn = status.signedIn.includes(service.kind);
              return (
                <Button
                  key={service.id}
                  size="sm"
                  variant="outline"
                  disabled={busy !== null}
                  aria-label={
                    signedIn
                      ? `${service.label}: signed in. Sign in again`
                      : `Sign in to ${service.label}`
                  }
                  onClick={() =>
                    void run(
                      service.id,
                      { type: "signIn", service: service.id },
                      `Signed in to ${service.label}. Choose Test and choose model to see its models.`,
                    )
                  }
                >
                  {busy === service.id ? (
                    <Loader2 className="animate-spin" />
                  ) : (
                    signedIn && <CheckCircle2 className="text-success" />
                  )}
                  {service.label}
                </Button>
              );
            })}
          </div>
          <p className="text-xs text-muted-foreground">
            {busy !== null && busy !== "setUp" && SERVICES.some((s) => s.id === busy)
              ? "A sign-in window and your browser have opened. Finish there, then come back."
              : "Choose an account to sign in. CLIProxyAPI opens a window and your browser; this app never sees your password."}
          </p>
        </>
      )}
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
      {note && !error && (
        <p role="status" className="text-xs text-success">
          {note}
        </p>
      )}
    </div>
  );
}
