import { useEffect, useState } from "react";

import type { SandboxBackendChoice, SandboxStatus } from "@/bindings";
import { Switch } from "@/components/ui/switch";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";
import { cn } from "@/lib/utils";

import { Field } from "./Field";
import { updateSettings, useSettings } from "./settings-store";

interface BackendOption {
  value: SandboxBackendChoice;
  label: string;
  summary: string;
  caveat?: string;
}

const BACKENDS: readonly BackendOption[] = [
  {
    value: "processContainer",
    label: "Process container",
    summary:
      "The workspace is read-only, the only place a command can write is a scratch folder that is deleted afterwards, other folders are off limits, and there is no network.",
  },
  {
    value: "isolationSession",
    label: "Isolation session",
    summary: "Runs in a separate Windows user session that cannot see your workspace.",
    caveat:
      "Its network access cannot be restricted by the sandbox library, so a command can reach the internet.",
  },
];

function availability(status: SandboxStatus | null, value: SandboxBackendChoice): boolean | null {
  if (!status) return null;
  return value === "processContainer"
    ? status.processContainerAvailable
    : status.isolationSessionAvailable;
}

function summaryLine(status: SandboxStatus | null, enabled: boolean): string {
  if (!status) return "Checking this computer…";
  if (status.active) return "The assistant can propose commands. Each one needs your approval.";
  if (!enabled) return "Off: the assistant is not offered the command tool.";
  return "The selected sandbox is not available on this computer, so the assistant is not offered the command tool.";
}

export function SandboxSettings() {
  const s = useSettings();
  const [status, setStatus] = useState<SandboxStatus | null>(null);

  const [refreshTick, setRefreshTick] = useState(0);

  // Re-read after every committed settings change: availability and "active" depend on saved settings.
  useEffect(() => {
    let cancelled = false;
    void api
      .getSandboxStatus()
      .then((next) => !cancelled && setStatus(next))
      .catch((error) => notify("error", errorMessage(error)));
    return () => {
      cancelled = true;
    };
  }, [s.sandboxEnabled, s.sandboxBackend, refreshTick]);

  const change = (patch: Parameters<typeof updateSettings>[0]) => {
    void updateSettings(patch)
      .then(() => setRefreshTick((n) => n + 1))
      .catch((error) => notify("error", errorMessage(error)));
  };

  return (
    <div className="divide-y">
      <Field
        id="sandbox-enabled"
        label="Allow sandboxed commands"
        hint="Lets the assistant ask to run a command line in a Windows sandbox and read what it prints. You see the exact command and approve it first, every time."
        control={
          <Switch
            id="sandbox-enabled"
            checked={s.sandboxEnabled}
            onCheckedChange={(v) => change({ sandboxEnabled: v })}
          />
        }
      >
        <p
          role="status"
          className={cn("text-xs", status?.active ? "text-foreground" : "text-muted-foreground")}
        >
          {summaryLine(status, s.sandboxEnabled)}
        </p>
      </Field>

      <Field id="sandbox-backend" label="Sandbox type">
        <div role="radiogroup" aria-label="Sandbox type" className="space-y-2">
          {BACKENDS.map((option) => {
            const available = availability(status, option.value);
            const selected = s.sandboxBackend === option.value;
            return (
              <label
                key={option.value}
                className={cn(
                  "flex cursor-pointer gap-3 rounded-lg border p-3 text-sm transition-colors",
                  selected ? "border-foreground/40 bg-secondary/60" : "hover:bg-secondary/30",
                  available === false && "cursor-not-allowed opacity-60",
                )}
              >
                <input
                  type="radio"
                  name="sandbox-backend"
                  className="mt-1 accent-[var(--primary)]"
                  checked={selected}
                  disabled={available === false}
                  onChange={() => change({ sandboxBackend: option.value })}
                />
                <span className="min-w-0 space-y-1">
                  <span className="block font-medium">
                    {option.label}
                    {option.value === "processContainer" && (
                      <span className="ml-2 text-xs font-normal text-muted-foreground">
                        Recommended
                      </span>
                    )}
                  </span>
                  <span className="block text-xs text-muted-foreground">{option.summary}</span>
                  {option.caveat && (
                    <span className="block text-xs text-warning">{option.caveat}</span>
                  )}
                  {available === false && (
                    <span className="block text-xs text-muted-foreground">
                      Not available on this computer.
                    </span>
                  )}
                </span>
              </label>
            );
          })}
        </div>
      </Field>
    </div>
  );
}
