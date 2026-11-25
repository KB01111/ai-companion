import { useEffect, useState } from "react";

import type { DesktopDriverChoice, DriverId, DriverStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

import { Field } from "./Field";
import { Segmented } from "./Segmented";
import { updateSettings, useSettings } from "./settings-store";

const ABOUT: Record<DriverId, string> = {
  "agent-desktop":
    "Operates native apps through Windows accessibility. Fast, works without screenshots.",
  "cua-driver": "Operates native apps with accessibility plus screenshots. Signed by Cua AI.",
  "agent-browser":
    "Browses in the assistant's own Chrome, separate from yours: no logins or cookies.",
};

type DriverActionType = "install" | "remove" | "forceExit";

function megabytes(bytes: number): string {
  return `${Math.max(1, Math.round(bytes / 1_000_000))} MB`;
}

/** Install, remove and choose the third-party drivers that let the assistant use the computer. */
export function ComputerDrivers() {
  const settings = useSettings();
  const [drivers, setDrivers] = useState<DriverStatus[] | null>(null);
  const [busy, setBusy] = useState<{ id: DriverId; type: DriverActionType } | null>(null);
  const [loadError, setLoadError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let active = true;
    void api
      .computerDrivers()
      .then((value) => {
        if (!active) return;
        setDrivers(value);
        setLoadError(undefined);
      })
      .catch((e: unknown) => active && setLoadError(errorMessage(e)));
    return () => {
      active = false;
    };
  }, [attempt]);
  const installed = (id: DriverId) => drivers?.some((d) => d.id === id && d.installed) ?? false;
  const act = (id: DriverId, type: DriverActionType) => {
    setBusy({ id, type });
    void api
      .computerDriverAction({ type, id })
      .then((value) => {
        setDrivers(value);
        const label = drivers?.find((driver) => driver.id === id)?.label ?? id;
        if (type === "forceExit")
          notify("info", `Stopped ${label} processes. You can remove the driver now.`);
        if (type === "remove") {
          if (id === "agent-browser") change({ browserDriver: false });
          else if (settings.desktopDriver === id) change({ desktopDriver: "off" });
        }
      })
      .catch((e: unknown) => notify("error", errorMessage(e)))
      .finally(() => setBusy(null));
  };
  const change = (patch: Parameters<typeof updateSettings>[0]) =>
    void updateSettings(patch).catch((e: unknown) => notify("error", errorMessage(e)));

  const desktopOptions: { value: DesktopDriverChoice; label: string; name?: string }[] = [
    { value: "off", label: "Off", name: "No desktop driver" },
    { value: "agent-desktop", label: "agent-desktop" },
    { value: "cua-driver", label: "Cua Driver" },
  ];

  return (
    <>
      <Field
        id="desktop-driver"
        label="Desktop driver"
        hint="Lets the assistant read and operate apps on this computer. Off until you pick an installed driver."
      >
        <Segmented
          label="Desktop driver"
          className="max-w-md"
          options={desktopOptions.map((o) => ({
            ...o,
            disabled: o.value !== "off" && !installed(o.value),
          }))}
          value={settings.desktopDriver}
          onChange={(value) => change({ desktopDriver: value })}
        />
      </Field>
      <Field
        id="browser-driver"
        label="Let the assistant browse"
        hint="Uses agent-browser in the assistant's own isolated browser. Needs agent-browser and the browser runtime."
        control={
          <Switch
            id="browser-driver"
            checked={settings.browserDriver}
            disabled={!settings.browserDriver && !installed("agent-browser")}
            onCheckedChange={(value) => change({ browserDriver: value })}
          />
        }
      />
      {loadError && drivers === null ? (
        <div className="space-y-2 py-3">
          <p role="alert" className="text-xs text-destructive">
            {loadError}
          </p>
          <Button size="sm" variant="outline" onClick={() => setAttempt((n) => n + 1)}>
            Try again
          </Button>
        </div>
      ) : drivers === null ? (
        <p className="py-3 text-xs text-muted-foreground">Checking drivers…</p>
      ) : (
        <ul aria-label="Computer-use drivers" className="divide-y divide-border/60">
          {drivers.map((d) => (
            <li key={d.id} className="flex items-start gap-3 py-3">
              <div className="min-w-0 flex-1 text-xs">
                <p className="text-sm font-medium">
                  {d.label} <span className="font-normal text-muted-foreground">{d.version}</span>
                </p>
                <p className="mt-0.5 leading-5 text-muted-foreground">{ABOUT[d.id]}</p>
                <p className="mt-0.5 text-caption text-muted-foreground">
                  {d.license} ·{" "}
                  {d.installed ? "Installed" : `${megabytes(d.downloadBytes)} download from GitHub`}
                </p>
              </div>
              <div className="flex shrink-0 flex-col items-end gap-1">
                {d.installed && (
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={busy !== null}
                    aria-label={`Force exit ${d.label}`}
                    onClick={() => act(d.id, "forceExit")}
                  >
                    {busy?.id === d.id && busy.type === "forceExit" ? "Exiting…" : "Force exit"}
                  </Button>
                )}
                <Button
                  size="sm"
                  variant={d.installed ? "ghost" : "outline"}
                  disabled={busy !== null}
                  aria-label={`${d.installed ? "Remove" : "Install"} ${d.label}`}
                  onClick={() => act(d.id, d.installed ? "remove" : "install")}
                >
                  {busy?.id === d.id && busy.type !== "forceExit"
                    ? "Working…"
                    : d.installed
                      ? "Remove"
                      : "Install"}
                </Button>
              </div>
            </li>
          ))}
        </ul>
      )}
      <p className="px-1 pb-2 text-caption leading-5 text-muted-foreground">
        Drivers are pinned open-source releases, checked against known hashes before every start.
        Each runs with its own private folder. Force exit closes that driver's managed processes and
        ends its sessions in active chats; those chats can no longer call that driver. Removing the
        browser driver turns its setting off. Tavily web search remains available separately.
      </p>
    </>
  );
}
