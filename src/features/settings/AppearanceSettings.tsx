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

/** Each swatch wears its own preset (`data-accent`), so it is painted from that preset's real
 * background colours in tokens.css rather than a copy of them. */
const accents: readonly { value: Accent; label: string }[] = [
  { value: "midnight", label: "Midnight" },
  { value: "aurora", label: "Aurora" },
  { value: "ember", label: "Ember" },
  { value: "forest", label: "Forest" },
  { value: "rose", label: "Rose" },
  { value: "graphite", label: "Graphite" },
];

const TEXT_SIZES = [12, 13, 14, 15, 16, 17, 18, 19, 20] as const;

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
                <span aria-hidden className="accent-swatch" data-accent={item.value} />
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
        description="A slow rain of glyphs behind the window that reacts to what the assistant is doing. Move the pointer across it to stir the columns."
      >
        <GraphicsSettings />
      </SettingsGroup>
    </div>
  );
}
