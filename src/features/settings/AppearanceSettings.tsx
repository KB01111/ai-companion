import type { Accent, Theme } from "@/bindings";
import { notify } from "@/features/notices/notice-store";
import { errorMessage } from "@/lib/tauri";
import { Field } from "./Field";
import { GraphicsSettings } from "./GraphicsSettings";
import { Segmented } from "./Segmented";
import { SettingsGroup } from "./SettingsGroup";
import { updateSettings, useSettings } from "./settings-store";

const themes: readonly { value: Theme; label: string }[] = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
  { value: "system", label: "System" },
];

/** Swatches are painted from each preset's own three background colours (as in tokens.css). */
const accents: readonly { value: Accent; label: string; swatch: string }[] = [
  {
    value: "midnight",
    label: "Midnight",
    swatch: "oklch(0.62 0.19 258), oklch(0.88 0.06 230), oklch(0.54 0.18 282)",
  },
  {
    value: "aurora",
    label: "Aurora",
    swatch: "oklch(0.72 0.12 195), oklch(0.66 0.15 265), oklch(0.7 0.13 320)",
  },
  {
    value: "ember",
    label: "Ember",
    swatch: "oklch(0.8 0.14 85), oklch(0.7 0.18 45), oklch(0.66 0.2 12)",
  },
  {
    value: "forest",
    label: "Forest",
    swatch: "oklch(0.82 0.15 150), oklch(0.72 0.12 195), oklch(0.78 0.14 112)",
  },
  {
    value: "rose",
    label: "Rose",
    swatch: "oklch(0.78 0.13 25), oklch(0.67 0.2 350), oklch(0.68 0.18 305)",
  },
  {
    value: "graphite",
    label: "Graphite",
    swatch: "oklch(0.8 0.02 240), oklch(0.68 0.03 262), oklch(0.74 0.03 300)",
  },
];

const TEXT_SIZES = [12, 14, 16, 18, 20] as const;

const save = (patch: Parameters<typeof updateSettings>[0]) =>
  void updateSettings(patch).catch((e: unknown) => notify("error", errorMessage(e)));

export function AppearanceSettings() {
  const { theme, accent, textSize } = useSettings();
  return (
    <div className="space-y-6 pb-4">
      <SettingsGroup title="Look">
        <Field
          id="theme"
          label="Theme"
          control={
            <Segmented
              label="Theme"
              className="w-60"
              options={themes}
              value={theme}
              onChange={(value) => save({ theme: value })}
            />
          }
        />
        <Field
          id="accent"
          label="Accent"
          hint="Colours the interface, the animated background and the effects."
        >
          <div role="radiogroup" aria-label="Accent" className="flex flex-wrap gap-2">
            {accents.map((item) => (
              <button
                key={item.value}
                type="button"
                role="radio"
                aria-checked={accent === item.value}
                aria-label={item.label}
                title={item.label}
                onClick={() => save({ accent: item.value })}
                className="accent-option"
              >
                <span
                  aria-hidden
                  className="accent-swatch"
                  style={{ background: `linear-gradient(135deg, ${item.swatch})` }}
                />
                {item.label}
              </button>
            ))}
          </div>
        </Field>
        <Field
          id="text-size"
          label="Chat text size"
          control={
            <div className="w-36">
              <select
                id="text-size"
                className="settings-select"
                value={textSize}
                onChange={(e) => save({ textSize: Number(e.target.value) })}
              >
                <option value={0}>Default</option>
                {TEXT_SIZES.map((size) => (
                  <option key={size} value={size}>
                    {size}px
                  </option>
                ))}
              </select>
            </div>
          }
        />
      </SettingsGroup>
      <SettingsGroup
        title="Background"
        description="Glowing neon dots that gather into spinning spheres and react to what the assistant is doing. Drag across a sphere to pull some of its dots away."
      >
        <GraphicsSettings />
      </SettingsGroup>
    </div>
  );
}
