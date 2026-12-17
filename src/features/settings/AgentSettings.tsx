import { useState, type CSSProperties } from "react";

import { Badge } from "@/components/ui/badge";
import type { SettingsPatch } from "@/bindings";
import { LogoTile } from "@/components/brand/Logo";
import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { notify } from "@/features/notices/notice-store";
import { useAgentVisual } from "@/graphics/agent-state";
import type { AgentVisualState } from "@/graphics/protocol";
import { useStore } from "@/lib/store";
import { errorMessage } from "@/lib/tauri";
import { nativePrimeRuntime } from "@/runtime/native-runtime";

import { CapabilitySettings } from "./CapabilitySettings";
import { ComputerDrivers } from "./ComputerDrivers";
import { EngineSettings } from "./EngineSettings";
import { Field } from "./Field";
import { Segmented } from "./Segmented";
import { SettingsGroup } from "./SettingsGroup";
import { PACES, PRIME_LIMITS, formatPatience, paceFor, type Limits } from "./prime-limits";
import { updateSettings, useSettings } from "./settings-store";

const ACTIVITY: Partial<Record<AgentVisualState, string>> = {
  thinking: "Thinking",
  streaming: "Answering",
  tool: "Using a tool",
  "awaiting-approval": "Waiting for you",
};

function PrimeStatus() {
  const available = useStore(nativePrimeRuntime);
  const visual = useAgentVisual();
  const activity = ACTIVITY[visual];
  // Only real work pings; a runtime that is merely ready holds a still dot.
  const tone = !available
    ? "off"
    : visual === "awaiting-approval"
      ? "warn"
      : activity
        ? "live"
        : "ready";
  return (
    <Badge as="p" role="status" dot tone={tone}>
      {available ? (activity ?? "Ready") : "Not available in this build"}
    </Badge>
  );
}

/** A row of pips: the step budget at a glance, filling with the aurora as it grows. */
function StepMeter({ steps }: { steps: number }) {
  const { max } = PRIME_LIMITS.steps;
  return (
    <div role="img" aria-label={`Step budget: ${steps} of ${max}`} className="prime-meter">
      {Array.from({ length: max }, (_, i) => (
        <span
          key={i}
          className="prime-pip"
          data-on={i < steps}
          style={{ "--i": i } as CSSProperties}
        />
      ))}
    </div>
  );
}

/** Who may work on a run: Prime alone, or Prime with up to two bounded helpers. */
function DelegationMap({ on }: { on: boolean }) {
  return (
    <svg
      viewBox="0 0 112 56"
      aria-hidden
      focusable="false"
      className="delegation-map h-14 w-28 shrink-0"
      data-on={on}
      fill="none"
    >
      <path className="delegation-link" pathLength={1} d="M16 28 C 34 28, 34 13, 52 13" />
      <path className="delegation-link" pathLength={1} d="M16 28 C 34 28, 34 43, 52 43" />
      <path
        className="delegation-link delegation-link--far"
        pathLength={1}
        d="M58 13 C 74 13, 76 22, 92 22"
      />
      <path
        className="delegation-link delegation-link--far"
        pathLength={1}
        d="M58 43 C 74 43, 76 34, 92 34"
      />
      <circle className="delegation-root" cx="16" cy="28" r="6.5" />
      <circle className="delegation-node" cx="55" cy="13" r="4.5" />
      <circle className="delegation-node" cx="55" cy="43" r="4.5" />
      <circle className="delegation-node delegation-node--far" cx="95" cy="22" r="3" />
      <circle className="delegation-node delegation-node--far" cx="95" cy="34" r="3" />
    </svg>
  );
}

export function AgentSettings() {
  const settings = useSettings();
  const [draft, setDraft] = useState<Partial<Limits & { computerUseSteps: number }>>({});
  const computerUseSteps = draft.computerUseSteps ?? settings.computerUseSteps;
  const change = (patch: SettingsPatch) => {
    const patchKeys = Object.keys(patch) as Array<keyof (Limits & { computerUseSteps: number })>;
    void updateSettings(patch)
      .catch((error: unknown) => notify("error", errorMessage(error)))
      .finally(() =>
        setDraft((prev) => {
          const next = { ...prev };
          for (const key of patchKeys) delete next[key];
          return next;
        }),
      );
  };
  // While a slider is being dragged the meter and labels follow the thumb; the value is saved on
  // release, so a drag is one write instead of dozens.
  const limits: Limits = {
    primeMaxSteps: draft.primeMaxSteps ?? settings.primeMaxSteps,
    primeStallTimeoutSecs: draft.primeStallTimeoutSecs ?? settings.primeStallTimeoutSecs,
    primeRetries: settings.primeRetries,
  };
  const pace = paceFor(limits);
  const about = PACES.find((item) => item.value === pace)?.about;
  const engineTitle =
    settings.agentEngine === "harness"
      ? "Helios harness"
      : settings.agentEngine === "pi"
        ? "Pi"
        : "Prime";
  const engineSubtitle =
    settings.agentEngine === "harness"
      ? "The default durable agent loop for chat, using Helios tools, approvals and sandbox."
      : settings.agentEngine === "pi"
        ? "Your own Pi agent for text chats; voice and schedules continue to use Prime."
        : "The Rust runtime behind chat, the companion, voice and your schedules.";

  return (
    <div className="stagger space-y-6 pb-4">
      <section aria-label="Agent runtime" className="prime-hero">
        <div className="flex items-center gap-4">
          <LogoTile interactive className="size-12 rounded-xl shadow-soft" />
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <h3 className="text-base font-semibold tracking-tight">{engineTitle}</h3>
              <PrimeStatus />
            </div>
            <p className="mt-0.5 text-xs text-muted-foreground">{engineSubtitle}</p>
          </div>
        </div>
        <div className="mt-4">
          <div className="mb-1.5 flex items-baseline justify-between text-xs">
            <span className="text-muted-foreground">Step budget per run</span>
            <span className="font-medium tabular-nums">{limits.primeMaxSteps} steps</span>
          </div>
          <StepMeter steps={limits.primeMaxSteps} />
        </div>
        <p className="mt-3 text-caption leading-5 text-muted-foreground">
          Your history, keys, folder access and approvals stay in Helios. Commands run in a
          locked-down container with no network.
        </p>
      </section>

      <EngineSettings />

      <SettingsGroup
        title="Pace"
        description="How far the Helios harness or Prime may go on one request. Changes apply from the next run. Pi follows its own limits."
        aside={
          pace !== "balanced" && (
            <Button
              variant="ghost"
              size="sm"
              className="h-7 px-2 text-xs text-muted-foreground"
              onClick={() => change(PACES[1]!.limits)}
            >
              Reset
            </Button>
          )
        }
      >
        <div className="space-y-2 py-3">
          <Segmented
            label="Pace"
            options={PACES}
            value={pace}
            onChange={(value) => change(PACES.find((item) => item.value === value)!.limits)}
          />
          <p key={pace ?? "custom"} className="animate-fade px-1 text-xs text-muted-foreground">
            {about ?? "Custom: tuned by hand below."}
          </p>
        </div>
        <Field
          id="prime-steps"
          label="Step budget"
          hint="One step is one round with the model, often ending in a tool call. When the budget runs out, Prime stops and tells you."
          control={<span className="setting-value">{limits.primeMaxSteps}</span>}
        >
          <Slider
            id="prime-steps"
            aria-label="Step budget"
            min={PRIME_LIMITS.steps.min}
            max={PRIME_LIMITS.steps.max}
            step={1}
            value={[limits.primeMaxSteps]}
            onValueChange={([value]) => setDraft((d) => ({ ...d, primeMaxSteps: value }))}
            onValueCommit={([value]) => value !== undefined && change({ primeMaxSteps: value })}
          />
        </Field>
        <Field
          id="prime-patience"
          label="Patience"
          hint="How long a silent model is given before the run is called off. Waiting on a tool or your approval does not count."
          control={
            <span className="setting-value">{formatPatience(limits.primeStallTimeoutSecs)}</span>
          }
        >
          <Slider
            id="prime-patience"
            aria-label="Patience"
            min={PRIME_LIMITS.stall.min}
            max={PRIME_LIMITS.stall.max}
            step={PRIME_LIMITS.stall.step}
            value={[limits.primeStallTimeoutSecs]}
            onValueChange={([value]) => setDraft((d) => ({ ...d, primeStallTimeoutSecs: value }))}
            onValueCommit={([value]) =>
              value !== undefined && change({ primeStallTimeoutSecs: value })
            }
          />
        </Field>
        <Field
          id="prime-retries"
          label="Retries"
          hint="Second chances when a provider fails before saying anything. An answer that has started is never retried."
        >
          <Segmented
            label="Retries"
            className="max-w-xs"
            options={[0, 1, 2, 3, 4].map((count) => ({
              value: count,
              label: count === 0 ? "Off" : String(count),
              name: count === 0 ? "No retries" : `${count} ${count === 1 ? "retry" : "retries"}`,
            }))}
            value={limits.primeRetries}
            onChange={(value) => change({ primeRetries: value })}
          />
        </Field>
      </SettingsGroup>

      <SettingsGroup title="Teamwork">
        <div className="flex items-center gap-4 py-3">
          <DelegationMap on={settings.primeSubagents} />
          <div className="min-w-0 flex-1">
            <Field
              id="prime-subagents"
              label="Let Prime delegate"
              hint="Prime can hand parts of a task to helpers: two at a time, two levels deep. They share this run's budget and never get wider access than Prime has."
              control={
                <Switch
                  id="prime-subagents"
                  checked={settings.primeSubagents}
                  onCheckedChange={(value) => change({ primeSubagents: value })}
                />
              }
            />
          </div>
        </div>
      </SettingsGroup>

      <SettingsGroup
        title="Computer use"
        description="Applies when the assistant operates apps or browser pages for you. Approvals follow the agent profile: with full accept, actions run without asking."
      >
        <ComputerDrivers />
        <Field
          id="computer-use-steps"
          label="Computer-use step budget"
          hint="Each look at the screen and each click or keystroke is one step, so these runs need more room than a normal answer."
          control={<span className="setting-value">{computerUseSteps}</span>}
        >
          <Slider
            id="computer-use-steps"
            aria-label="Computer-use step budget"
            min={PRIME_LIMITS.computerUseSteps.min}
            max={PRIME_LIMITS.computerUseSteps.max}
            step={PRIME_LIMITS.computerUseSteps.step}
            value={[computerUseSteps]}
            onValueChange={([value]) => setDraft((d) => ({ ...d, computerUseSteps: value }))}
            onValueCommit={([value]) => value !== undefined && change({ computerUseSteps: value })}
          />
        </Field>
        <Field
          id="computer-use-screenshots"
          label="Send screenshots to the model"
          hint="Lets a vision-capable model see the screen, which helps with apps that expose little to accessibility. Whatever is on screen is then sent to your model provider. Off: the model reads only the list of on-screen controls, and screenshots stay on this device."
          control={
            <Switch
              id="computer-use-screenshots"
              checked={settings.computerUseScreenshots}
              onCheckedChange={(value) => change({ computerUseScreenshots: value })}
            />
          }
        />
      </SettingsGroup>

      <SettingsGroup
        title="Capability services"
        description="Separate keys for vision, transcription, speech and web search, apart from your chat provider. Files leave this device only when you request a capability."
      >
        <CapabilitySettings />
      </SettingsGroup>

      <SettingsGroup title="Reach">
        <Field
          id="web-search-enabled"
          label="Allow web search"
          hint="Lets the assistant ask to search the web or read a public page. You approve every request, and private or local addresses are always blocked. Needs the Tavily key in Capability services."
          control={
            <Switch
              id="web-search-enabled"
              checked={settings.webSearchEnabled}
              onCheckedChange={(value) => change({ webSearchEnabled: value })}
            />
          }
        />
      </SettingsGroup>

      <p className="px-1 text-caption leading-5 text-muted-foreground">
        Results from before Prime remain available to read; continuing one starts a fresh Prime run.
      </p>
    </div>
  );
}
