import type { GraphicsProfile } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { useGraphicsStatus } from "@/graphics/status";
import { notify } from "@/features/notices/notice-store";
import { errorMessage } from "@/lib/tauri";

import { Field } from "./Field";
import { updateSettings, useSettings } from "./settings-store";

const PROFILES: readonly { value: GraphicsProfile; label: string; hint: string }[] = [
  { value: "ultra", label: "Ultra", hint: "Up to 240 FPS" },
  { value: "high", label: "High", hint: "Up to 120 FPS" },
  { value: "balanced", label: "Balanced", hint: "Up to 60 FPS" },
  { value: "eco", label: "Eco", hint: "30 FPS or lower" },
];

const MODE_LABEL = {
  "webgpu-worker": "WebGPU (worker thread)",
  "webgpu-main": "WebGPU (main thread)",
  "css-fallback": "CSS fallback",
  off: "Off",
} as const;

export function GraphicsSettings() {
  const s = useSettings();
  const g = useGraphicsStatus();
  const apply = (patch: Parameters<typeof updateSettings>[0]) =>
    void updateSettings(patch).catch((e: unknown) => notify("error", errorMessage(e)));

  return (
    <div className="divide-y">
      <Field
        id="gfx-enabled"
        label="Animated background"
        hint="A GPU-rendered aurora that reacts to what the assistant is doing. The interface looks the same without it."
        control={
          <Switch
            id="gfx-enabled"
            checked={s.graphicsEnabled}
            onCheckedChange={(v) => apply({ graphicsEnabled: v })}
          />
        }
      />

      <Field
        id="gfx-profile"
        label="Background quality"
        hint="Controls the animated background, not scrolling or typing. Your selection also applies on battery. Frame rate is limited by your display and system performance; reduced motion keeps the background still."
      >
        <div className="grid grid-cols-4 gap-1.5" role="radiogroup" aria-label="Graphics quality">
          {PROFILES.map((p) => (
            <Button
              key={p.value}
              role="radio"
              aria-checked={s.graphicsProfile === p.value}
              variant={s.graphicsProfile === p.value ? "secondary" : "outline"}
              size="sm"
              className="h-auto flex-col gap-0 py-1.5"
              disabled={!s.graphicsEnabled}
              onClick={() => apply({ graphicsProfile: p.value })}
            >
              <span className="text-xs font-medium">{p.label}</span>
              <span className="text-[10px] font-normal text-muted-foreground">{p.hint}</span>
            </Button>
          ))}
        </div>
      </Field>

      <Field id="gfx-intensity" label="Intensity">
        <Slider
          id="gfx-intensity"
          min={0}
          max={1}
          step={0.05}
          disabled={!s.graphicsEnabled}
          value={[s.auroraIntensity]}
          onValueCommit={([v]) => apply({ auroraIntensity: v ?? 0.6 })}
          aria-label="Aurora intensity"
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
