import { useState } from "react";

import type { GraphicsProfile } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { UNLIMITED_FPS } from "@/graphics/performance/profile";
import { useGraphicsStatus } from "@/graphics/status";
import { notify } from "@/features/notices/notice-store";
import { errorMessage } from "@/lib/tauri";

import { Field } from "./Field";
import { Segmented } from "./Segmented";
import { updateSettings, useSettings } from "./settings-store";

const PROFILES: readonly { value: GraphicsProfile; label: string; hint: string }[] = [
  { value: "ultra", label: "Ultra", hint: "Up to 240 FPS" },
  { value: "high", label: "High", hint: "Up to 120 FPS" },
  { value: "balanced", label: "Balanced", hint: "Up to 60 FPS" },
  { value: "eco", label: "Eco", hint: "30 FPS or lower" },
];

/**
 * "Overclock" here means matching high-refresh displays. The webview paints at most once per
 * display refresh, so a ceiling above the display's rate (e.g. 240 on a 120 Hz panel) renders at
 * the display rate.
 */
const FPS_OPTIONS: readonly { value: number; label: string }[] = [
  { value: 0, label: "Auto (follow quality)" },
  { value: 30, label: "30 FPS" },
  { value: 60, label: "60 FPS" },
  { value: 90, label: "90 FPS" },
  { value: 120, label: "120 FPS" },
  { value: 144, label: "144 FPS" },
  { value: 240, label: "240 FPS" },
  { value: UNLIMITED_FPS, label: "Unlimited (every refresh)" },
];

const QUALITY_NOTE = [
  "",
  "Resolution slightly reduced to hold the frame rate.",
  "Resolution and detail reduced to hold the frame rate.",
  "Resolution and detail strongly reduced; the frame rate could not be held.",
  "Resolution and detail at their lowest, to keep the display's own compositing smooth.",
] as const;

const MODE_LABEL = {
  "webgpu-worker": "WebGPU (worker thread)",
  "webgpu-main": "WebGPU (main thread)",
  "css-fallback": "CSS fallback",
  off: "Off",
} as const;

export function GraphicsSettings() {
  const s = useSettings();
  const g = useGraphicsStatus();
  // The value under the thumb while dragging; saved only when the drag ends.
  const [intensityDraft, setIntensityDraft] = useState<number | null>(null);
  const [customFps, setCustomFps] = useState<string | null>(null);
  const customRate = customFps !== null || !FPS_OPTIONS.some((option) => option.value === s.maxFps);
  const intensity = intensityDraft ?? s.auroraIntensity;
  const apply = (patch: Parameters<typeof updateSettings>[0]) =>
    void updateSettings(patch).catch((e: unknown) => notify("error", errorMessage(e)));

  return (
    <div className="divide-y">
      <Field
        id="gfx-enabled"
        label="Animated background"
        hint="GPU-rendered glyph rain and soft light that react to what the assistant is doing: sonar rings while it searches the web, a scanning light while it reads, denser columns while it runs commands. The interface works the same without it."
        control={
          <Switch
            id="gfx-enabled"
            checked={s.graphicsEnabled}
            onCheckedChange={(v) => apply({ graphicsEnabled: v })}
          />
        }
      />

      <Field
        id="gfx-ui-effects"
        label="Interface effects"
        hint="Glowing edges on the message box and a live indicator while the assistant works. Uses the same GPU renderer; a still version is shown when this is off."
        control={
          <Switch
            id="gfx-ui-effects"
            checked={s.uiEffects}
            disabled={!s.graphicsEnabled}
            onCheckedChange={(v) => apply({ uiEffects: v })}
          />
        }
      />

      <Field
        id="gfx-profile"
        label="Background quality"
        hint="Controls the animated background, not scrolling or typing. Your selection also applies on battery. Frame rate is limited by your display and system performance; reduced motion keeps the background still."
      >
        <Segmented
          label="Graphics quality"
          options={PROFILES}
          value={s.graphicsProfile}
          disabled={!s.graphicsEnabled}
          onChange={(value) => apply({ graphicsProfile: value })}
        />
        <div className="flex flex-wrap items-center justify-between gap-3 pt-2">
          <div className="min-w-[min(12rem,100%)] flex-1">
            <Label htmlFor="gfx-max-fps" className="text-xs font-medium">
              Max frame rate
            </Label>
            <p className="text-caption text-muted-foreground">
              Auto uses the quality level&apos;s rate. A chosen rate applies to every level but
              cannot exceed your display&apos;s refresh rate.
            </p>
          </div>
          <div className="w-48 max-w-full">
            <select
              id="gfx-max-fps"
              aria-label="Max frame rate"
              className="settings-select"
              disabled={!s.graphicsEnabled}
              value={customRate ? "custom" : s.maxFps}
              onChange={(event) => {
                if (event.target.value === "custom") {
                  setCustomFps(String(s.maxFps || 60));
                } else {
                  setCustomFps(null);
                  apply({ maxFps: Number(event.target.value) });
                }
              }}
            >
              {FPS_OPTIONS.map((o) => (
                <option key={o.value} value={o.value}>
                  {o.label}
                </option>
              ))}
              <option value="custom">Custom frame rate</option>
            </select>
          </div>
        </div>
        {customRate && (
          <form
            className="flex flex-wrap items-end gap-2"
            onSubmit={(event) => {
              event.preventDefault();
              const rate = Number(customFps ?? s.maxFps);
              if (Number.isInteger(rate) && rate >= 15 && rate <= UNLIMITED_FPS) {
                apply({ maxFps: rate });
                setCustomFps(null);
              }
            }}
          >
            <div className="space-y-1">
              <Label htmlFor="custom-fps">Custom limit (15–1000 FPS)</Label>
              <Input
                id="custom-fps"
                type="number"
                min={15}
                max={UNLIMITED_FPS}
                step={1}
                required
                disabled={!s.graphicsEnabled}
                value={customFps ?? s.maxFps}
                onChange={(event) => setCustomFps(event.target.value)}
              />
            </div>
            <Button type="submit" size="sm" variant="outline" disabled={!s.graphicsEnabled}>
              Apply
            </Button>
          </form>
        )}
      </Field>

      <Field
        id="gfx-intensity"
        label="Intensity"
        control={
          <span className="setting-value" aria-hidden>
            {Math.round(intensity * 100)}%
          </span>
        }
      >
        <Slider
          id="gfx-intensity"
          min={0}
          max={1}
          step={0.05}
          disabled={!s.graphicsEnabled}
          value={[intensity]}
          onValueChange={([v]) => setIntensityDraft(v ?? null)}
          onValueCommit={([v]) => {
            setIntensityDraft(null);
            apply({ auroraIntensity: v ?? 0.6 });
          }}
          aria-label="Background intensity"
        />
      </Field>

      <div className="space-y-1 py-3 text-xs">
        <div className="font-medium text-foreground">Renderer</div>
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-0.5 text-muted-foreground">
          <dt>Mode</dt>
          <dd>{MODE_LABEL[g.mode]}</dd>
          <dt>WebGPU</dt>
          <dd>{g.webgpuAvailable ? "available" : "not available"}</dd>
          {g.adapter && (
            <>
              <dt>Adapter</dt>
              <dd className="truncate">{g.adapter}</dd>
            </>
          )}
          <dt>Applied profile</dt>
          <dd>
            {g.effectiveProfile} ({g.targetFps} FPS target)
          </dd>
          <dt>Background frame rate</dt>
          <dd>
            {g.mode === "webgpu-worker" || g.mode === "webgpu-main"
              ? g.suspended
                ? "Paused"
                : g.targetFps === 1
                  ? "Static (reduced motion)"
                  : `${g.fps.toFixed(1)} FPS (submitted)`
              : "Not rendering with WebGPU"}
          </dd>
          {g.quality > 0 && (
            <>
              <dt>Auto-tuning</dt>
              <dd>{QUALITY_NOTE[Math.min(g.quality, QUALITY_NOTE.length - 1)]}</dd>
            </>
          )}
          {g.failure && (
            <>
              <dt>Fallback reason</dt>
              <dd className="text-warning">{g.failure}</dd>
            </>
          )}
        </dl>
        <p className="pt-1 text-muted-foreground">
          WebGPU renders the background on the selected adapter. FPS counts submitted frames; GPU
          execution time and displayed frames are not measured.
        </p>
      </div>
    </div>
  );
}
