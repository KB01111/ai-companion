import { Loader2 } from "lucide-react";
import { useEffect, useState } from "react";

import type { AppInfo, UpdateStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

import { Field } from "./Field";
import { DataSettings } from "./DataSettings";

export function AboutSettings() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [update, setUpdate] = useState<UpdateStatus | null>(null);
  const [checking, setChecking] = useState(false);
  const [confirming, setConfirming] = useState(false);

  useEffect(() => {
    void api
      .getAppInfo()
      .then(setInfo)
      .catch((e: unknown) => notify("error", errorMessage(e)));
  }, []);

  async function check(install = false) {
    setConfirming(false);
    setChecking(true);
    try {
      setUpdate(await api.checkForUpdates(install));
    } catch (error) {
      notify("error", errorMessage(error));
    } finally {
      setChecking(false);
    }
  }

  return (
    <div className="divide-y">
      <div className="space-y-1 py-3 text-sm">
        <div className="text-base font-semibold">AI Companion {info?.version}</div>
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-0.5 text-xs text-muted-foreground">
          <dt>WebView2</dt>
          <dd>{info?.webviewVersion ?? "unknown"}</dd>
          <dt>Data folder</dt>
          <dd className="truncate font-mono" title={info?.dataDir}>
            {info?.dataDir}
          </dd>
        </dl>
        <p className="pt-2 text-xs text-muted-foreground">
          No telemetry or analytics. Provider requests use the native backend and your own key.
          Configured builds also contact GitHub when you check for updates and download an
          installer.
        </p>
      </div>

      <Field
        id="updates"
        label="Updates"
        hint={update?.message ?? "Updates are signature-verified before they are installed."}
      >
        <Button size="sm" variant="outline" disabled={checking} onClick={() => void check(false)}>
          {checking && <Loader2 className="animate-spin" />} Check for updates
        </Button>
        {update?.available && !confirming && (
          <Button size="sm" disabled={checking} onClick={() => setConfirming(true)}>
            Install update…
          </Button>
        )}
        {confirming && (
          <div role="alertdialog" aria-label="Install update" className="space-y-2">
            <p className="text-sm">
              Stop or finish active work and save or discard unsaved answers first. Installation
              stops remaining work and restarts the app. A failed download can be retried.
            </p>
            <Button size="sm" disabled={checking} onClick={() => void check(true)}>
              Confirm installation and restart
            </Button>
            <Button size="sm" variant="outline" onClick={() => setConfirming(false)}>
              Cancel
            </Button>
          </div>
        )}
      </Field>
      <DataSettings />
    </div>
  );
}
