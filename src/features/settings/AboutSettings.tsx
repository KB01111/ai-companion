import { Loader2 } from "lucide-react";
import { useEffect, useState } from "react";

import type { AppInfo, UpdateStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

import { Field } from "./Field";
import { updateSettings, useSettings } from "./settings-store";

export function AboutSettings() {
  const { copilotkitLicenseKey } = useSettings();
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [update, setUpdate] = useState<UpdateStatus | null>(null);
  const [checking, setChecking] = useState(false);
  const [license, setLicense] = useState(copilotkitLicenseKey);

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

      <Field
        id="copilotkit-license"
        label="CopilotKit license key"
        hint={
          <>
            Interface actions and app context are provided by CopilotKit. It runs the assistant
            inside the app instead of behind its own server, which CopilotKit lists as a licensed
            feature for production use. Leave empty for personal evaluation; a key can be entered
            here if you have one.
          </>
        }
      >
        <div className="flex gap-2">
          <Input
            id="copilotkit-license"
            value={license}
            onChange={(e) => setLicense(e.target.value)}
            placeholder="Optional"
            spellCheck={false}
            className="h-8 font-mono text-xs"
          />
          <Button
            size="sm"
            variant="outline"
            disabled={license.trim() === copilotkitLicenseKey}
            onClick={() =>
              void updateSettings({ copilotkitLicenseKey: license.trim() })
                .then(() => notify("info", "Saved. It applies the next time the app starts."))
                .catch((e: unknown) => notify("error", errorMessage(e)))
            }
          >
            Save
          </Button>
        </div>
      </Field>
    </div>
  );
}
