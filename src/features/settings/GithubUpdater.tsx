import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { useEffect, useRef, useState } from "react";

import type { GithubUpdateStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

import { Field } from "./Field";
import { SettingsGroup } from "./SettingsGroup";

/** Check GitHub for a newer Preview release and install it only after an explicit confirmation. */
export function GithubUpdater() {
  const [status, setStatus] = useState<GithubUpdateStatus | null>(null);
  const [operation, setOperation] = useState<"check" | "install" | null>(null);
  const [confirming, setConfirming] = useState(false);
  const busy = operation !== null;
  const installButton = useRef<HTMLButtonElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const restoreFocus = useRef(false);

  useEffect(() => {
    if (confirming && !busy) {
      cancelButton.current?.focus();
    } else if (!busy && restoreFocus.current) {
      restoreFocus.current = false;
      installButton.current?.focus();
    }
  }, [confirming, busy]);

  function closeConfirmation() {
    restoreFocus.current = true;
    setConfirming(false);
  }

  async function check() {
    if (busy) return;
    setConfirming(false);
    setOperation("check");
    try {
      setStatus(await api.checkGithubUpdate());
    } catch (error) {
      notify("error", errorMessage(error));
    } finally {
      setOperation(null);
    }
  }

  async function install() {
    if (busy || !status?.releaseIdentity) return;
    setOperation("install");
    try {
      // On success the app exits to let the installer replace it, so this normally never returns.
      await api.installGithubUpdate(status.releaseIdentity);
    } catch (error) {
      notify("error", errorMessage(error));
      if (error && typeof error === "object" && "code" in error && error.code === "not_found") {
        setStatus({ ...status, releaseIdentity: null, message: errorMessage(error) });
      }
      closeConfirmation();
    } finally {
      setOperation(null);
    }
  }

  return (
    <SettingsGroup title="Preview updates">
      <Field
        id="github-updates"
        label="Update from GitHub"
        hint={
          operation === "install"
            ? "Downloading and verifying the update. Helios AI will close and the installer will restart it."
            : (status?.message ??
              "Looks for the latest Preview release on GitHub. Nothing is installed unless you confirm.")
        }
      >
        <Button
          size="sm"
          variant="outline"
          disabled={busy || confirming}
          onClick={() => void check()}
        >
          {operation === "check" && <Loader2 className="animate-spin" />}
          {operation === "check" ? "Checking…" : "Check GitHub for updates"}
        </Button>
        {status?.available && !confirming && (
          <Button
            ref={installButton}
            size="sm"
            disabled={busy}
            aria-disabled={!status.releaseIdentity}
            onClick={() => {
              if (status.releaseIdentity) setConfirming(true);
            }}
          >
            Install {status.version}…
          </Button>
        )}
        {status?.available && status.notes && (
          <pre className="max-h-40 overflow-auto whitespace-pre-wrap rounded-md bg-muted/40 p-2 text-xs text-muted-foreground">
            {status.notes}
          </pre>
        )}
        {confirming && (
          <div
            role="alertdialog"
            aria-label="Install update"
            className="space-y-2"
            onKeyDown={(event) => {
              if (event.key === "Escape" && !busy) {
                event.stopPropagation();
                closeConfirmation();
              }
            }}
          >
            <p className="text-sm">
              Preview builds are unsigned, so Windows may warn about them. The installer is checked
              against the release checksum before it runs. Finish or stop active work first:
              installing closes Helios AI and restarts it.
            </p>
            <Button size="sm" disabled={busy} onClick={() => void install()}>
              {operation === "install" && <Loader2 className="animate-spin" />}
              Download, install and restart
            </Button>
            <Button
              size="sm"
              ref={cancelButton}
              variant="outline"
              disabled={busy}
              onClick={closeConfirmation}
            >
              Cancel
            </Button>
          </div>
        )}
      </Field>
    </SettingsGroup>
  );
}
