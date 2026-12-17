import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { useState } from "react";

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
    if (busy) return;
    setOperation("install");
    try {
      // On success the app exits to let the installer replace it, so this normally never returns.
      await api.installGithubUpdate();
    } catch (error) {
      notify("error", errorMessage(error));
      setConfirming(false);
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
        <Button size="sm" variant="outline" disabled={busy} onClick={() => void check()}>
          {operation === "check" && <Loader2 className="animate-spin" />}
          {operation === "check" ? "Checking…" : "Check GitHub for updates"}
        </Button>
        {status?.available && !confirming && (
          <Button size="sm" disabled={busy} onClick={() => setConfirming(true)}>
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
              if (event.key === "Escape") {
                event.stopPropagation();
                setConfirming(false);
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
              variant="outline"
              disabled={busy}
              onClick={() => setConfirming(false)}
            >
              Cancel
            </Button>
          </div>
        )}
      </Field>
    </SettingsGroup>
  );
}
