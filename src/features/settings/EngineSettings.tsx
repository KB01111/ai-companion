import { useEffect, useState } from "react";

import type { AgentEngine, HarnessStatus, PiStatus, PiToolAccess, SettingsPatch } from "@/bindings";
import { Switch } from "@/components/ui/switch";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

import { Field } from "./Field";
import { Segmented } from "./Segmented";
import { SettingsGroup } from "./SettingsGroup";
import { updateSettings, useSettings } from "./settings-store";

const ENGINES: { value: AgentEngine; label: string; name: string }[] = [
  { value: "harness", label: "Helios harness", name: "Helios harness engine" },
  { value: "prime", label: "Prime", name: "Prime engine" },
  { value: "pi", label: "Pi", name: "Pi engine" },
];

const ACCESS: { value: PiToolAccess; label: string; name: string }[] = [
  { value: "readOnly", label: "Read only", name: "Pi may only read" },
  { value: "full", label: "Full access", name: "Pi may change files and run commands" },
];

/** Which agent runs new chats, and the interface blocks the model may answer with. */
export function EngineSettings() {
  const settings = useSettings();
  const [pi, setPi] = useState<PiStatus | null>(null);
  const [harness, setHarness] = useState<HarnessStatus | null>(null);
  const change = (patch: SettingsPatch) => {
    void updateSettings(patch).catch((error: unknown) => notify("error", errorMessage(error)));
  };
  const usesPi = settings.agentEngine === "pi";
  const usesHarness = settings.agentEngine === "harness";

  useEffect(() => {
    let current = true;
    api
      .getPiStatus()
      .then((status) => current && setPi(status))
      .catch(() => current && setPi(null));
    return () => {
      current = false;
    };
  }, []);

  useEffect(() => {
    if (!usesHarness) return;
    let current = true;
    api
      .getHarnessStatus()
      .then((status) => current && setHarness(status))
      .catch(() => current && setHarness(null));
    return () => {
      current = false;
    };
  }, [usesHarness]);

  return (
    <>
      <SettingsGroup
        title="Engine"
        description="Which agent answers new chats. Voice sessions and scheduled work always use Prime."
      >
        <div className="space-y-2 py-3">
          <Segmented
            label="Agent engine"
            className="max-w-md"
            options={ENGINES}
            value={settings.agentEngine}
            onChange={(value) => change({ agentEngine: value })}
          />
          {usesPi ? (
            <div className="space-y-2 px-1 text-xs text-muted-foreground">
              <p role="status" data-found={pi?.found ? "true" : "false"}>
                {pi === null ? "Looking for Pi…" : pi.detail}
                {pi?.found && pi.defaultModel && (
                  <>
                    {" "}
                    Model: <span className="font-medium text-foreground">{pi.defaultModel}</span>.
                  </>
                )}
              </p>
              <p>
                Pi is your own agent with its own models, sign-in and extensions. Helios keeps the
                conversation and shows the answer, but Pi&apos;s tools do not go through Helios
                approvals or its sandbox: they run as you. Pi accepts text only, with no
                attachments.
              </p>
            </div>
          ) : usesHarness ? (
            <div className="space-y-2 px-1 text-xs text-muted-foreground">
              <p role="status" data-found={harness?.found ? "true" : "false"}>
                {harness === null ? "Checking the Helios harness…" : harness.detail}
              </p>
              <p>
                The Helios harness plans, delegates to read-only helpers and checks its work in a
                durable agent loop, using your Helios provider and model. Every action it takes
                still runs inside Helios, behind the same approvals, workspace limits and sandbox as
                Prime. Messages with attachments are answered by Prime.
              </p>
            </div>
          ) : (
            <p className="px-1 text-xs text-muted-foreground">
              Prime runs with your Helios providers, approvals and a locked-down container.
            </p>
          )}
        </div>
        {usesPi && (
          <Field
            id="pi-tool-access"
            label="What Pi may do"
            hint={
              settings.piToolAccess === "full" ? (
                <span role="alert">
                  Pi can edit and write files, run commands and use your Pi extensions without
                  asking, anywhere your account can.
                </span>
              ) : (
                "Pi can read, search and list files. Your Pi extensions are not loaded."
              )
            }
          >
            <Segmented
              label="What Pi may do"
              className="max-w-xs"
              options={ACCESS}
              value={settings.piToolAccess}
              onChange={(value) => change({ piToolAccess: value })}
            />
          </Field>
        )}
      </SettingsGroup>

      <SettingsGroup title="Answers">
        <Field
          id="generative-ui"
          label="Interface blocks"
          hint="Lets the model answer with tables, figures, charts and clickable choices when they help. Offered to models with a known context window of at least 32k. They are built only from components Helios provides, and cannot run code."
          control={
            <Switch
              id="generative-ui"
              checked={settings.generativeUi}
              onCheckedChange={(value) => change({ generativeUi: value })}
            />
          }
        />
      </SettingsGroup>
    </>
  );
}
