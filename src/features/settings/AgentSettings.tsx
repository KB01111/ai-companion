import type { AgentHarness } from "@/bindings";
import { Switch } from "@/components/ui/switch";
import { notify } from "@/features/notices/notice-store";
import { errorMessage } from "@/lib/tauri";
import { cn } from "@/lib/utils";
import { resolveHarness, useRegisteredHarnesses } from "@/runtime/harness/registry";
import { nativePrimeRuntime } from "@/runtime/native-runtime";
import { useStore } from "@/lib/store";

import { Field } from "./Field";
import { updateSettings, useSettings } from "./settings-store";

interface HarnessOption {
  value: AgentHarness;
  label: string;
  badge?: string;
  summary: string;
}

const HARNESSES: readonly HarnessOption[] = [
  {
    value: "piDurable",
    label: "Pi Durable",
    badge: "Default",
    summary:
      "A durable harness that runs the agent loop and checkpoints every step, so a run cut off by a crash or restart continues where it stopped. Your keys, tools, approvals and history stay with the Rust runtime. Experimental: if another window already runs Pi, this one uses Rig for that run.",
  },
  {
    value: "rig",
    label: "Rig (Rust)",
    summary:
      "The built-in Rust runtime runs the whole loop itself. It also owns your history, keys, tools and approvals for every other harness.",
  },
];

export function AgentSettings() {
  const s = useSettings();
  useRegisteredHarnesses();
  const active = resolveHarness(s.agentHarness);
  const prime = useStore(nativePrimeRuntime);
  const change = (patch: Parameters<typeof updateSettings>[0]) => {
    void updateSettings(patch).catch((error: unknown) => notify("error", errorMessage(error)));
  };
  return (
    <div className="divide-y">
      {prime ? (
        <Field
          id="agent-prime"
          label="Agent runtime"
          hint="Native Prime orchestrates chat, companion, voice and explicitly configured schedules."
        >
          <p role="status">Prime (Rust)</p>
          <p className="text-xs text-muted-foreground">
            Helios owns your history, credentials, workspace grants and approvals. Missing runtime
            assets appear as a setup state.
          </p>
        </Field>
      ) : (
        <Field
          id="agent-harness"
          label="Agent harness"
          hint="The runtime that orchestrates turns, tool calls and recovery. Applies to new runs."
        >
          <div role="radiogroup" aria-label="Agent harness" className="grid gap-2 sm:grid-cols-2">
            {HARNESSES.map((h) => {
              const selected = s.agentHarness === h.value;
              return (
                <button
                  key={h.value}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  onClick={() => change({ agentHarness: h.value })}
                  className={cn(
                    "no-drag rounded-lg border p-3 text-left text-sm outline-hidden transition-colors",
                    "focus-visible:ring-2 focus-visible:ring-ring motion-reduce:transition-none forced-colors:border-[ButtonText]",
                    selected
                      ? "border-[var(--aurora-1)] bg-[color-mix(in_oklch,var(--aurora-1)_10%,transparent)]"
                      : "hover:bg-accent/40",
                  )}
                >
                  <span className="flex items-center gap-2 font-medium">
                    {h.label}
                    {h.badge && (
                      <span className="rounded-full bg-foreground/[0.08] px-1.5 py-0.5 text-[10px] font-medium tracking-wide text-muted-foreground uppercase">
                        {h.badge}
                      </span>
                    )}
                  </span>
                  <span className="mt-1 block text-xs text-muted-foreground">{h.summary}</span>
                </button>
              );
            })}
          </div>
          <p role="status" className="text-xs text-muted-foreground">
            {active.fellBack
              ? `${active.requested === "piDurable" ? "Pi Durable" : active.requested} is not available in this window, so runs use ${active.transport.label}.`
              : active.transport.id === "piDurable"
                ? "Runs use Pi Durable, or Rig when another window already runs Pi."
                : `Runs use ${active.transport.label}.`}
          </p>
        </Field>
      )}
      <Field
        id="web-search-enabled"
        label="Allow web search"
        hint="Lets the assistant ask to search the web or read a public page. You approve every request, and private or local addresses are always blocked. Needs a Tavily key under Providers."
        control={
          <Switch
            id="web-search-enabled"
            checked={s.webSearchEnabled}
            onCheckedChange={(v) => change({ webSearchEnabled: v })}
          />
        }
      />
    </div>
  );
}
