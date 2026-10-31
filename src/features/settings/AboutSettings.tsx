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

  useEffect(() => {
    void api
      .getAppInfo()
      .then(setInfo)
      .catch((e: unknown) => notify("error", errorMessage(e)));
  }, []);

  async function check() {
    setChecking(true);
    try {
      setUpdate(await api.checkForUpdates(false));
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
          No telemetry or analytics. The only network traffic is to the AI provider you choose, from
          the native backend, with your own key.
        </p>
      </div>

      <Field
        id="updates"
        label="Updates"
        hint={update?.message ?? "Updates are signature-verified before they are installed."}
      >
        <Button size="sm" variant="outline" disabled={checking} onClick={() => void check()}>
          {checking && <Loader2 className="animate-spin" />} Check for updates
        </Button>
      </Field>
      <DataSettings />
    </div>
  );
}
