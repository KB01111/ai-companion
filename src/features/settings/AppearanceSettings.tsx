import type { Accent, Theme } from "@/bindings";
import { notify } from "@/features/notices/notice-store";
import { useResolvedTheme } from "@/graphics/hooks";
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

/**
 * Each card paints its preview from its own preset (`data-accent`), so the surfaces, the action and
 * the link colour are that preset's real tokens in tokens.css rather than a copy of them; `data-look`
 * lets a nested card take that preset's dark values. Clean, which fresh settings start on, comes
 * first; every older preset keeps its colours.
 */
const accents: readonly { value: Accent; label: string; hint: string }[] = [
  { value: "clean", label: "Clean", hint: "Neutral greys, black-and-white actions" },
  { value: "midnight", label: "Midnight", hint: "Near-black navy, vivid blue" },
  { value: "aurora", label: "Aurora", hint: "Teal, indigo and orchid" },
  { value: "ember", label: "Ember", hint: "Warm amber and coral" },
  { value: "forest", label: "Forest", hint: "Green and moss" },
  { value: "rose", label: "Rose", hint: "Pink and violet" },
  { value: "graphite", label: "Graphite", hint: "Quiet, almost colourless" },
];

const TEXT_SIZES = [12, 13, 14, 15, 16, 17, 18, 19, 20] as const;

const save = (patch: Parameters<typeof updateSettings>[0]) =>
  void updateSettings(patch).catch((e: unknown) => notify("error", errorMessage(e)));

export function AppearanceSettings() {
  const { theme, accent, textSize } = useSettings();
  const resolvedTheme = useResolvedTheme(theme);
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
          <div role="radiogroup" aria-label="Accent" className="look-grid">
            {accents.map((item, index) => (
              <button
                key={item.value}
                type="button"
                role="radio"
                aria-checked={accent === item.value}
                aria-label={item.label}
                tabIndex={accent === item.value ? 0 : -1}
                onClick={() => save({ accent: item.value })}
                onKeyDown={(event) => {
                  const step =
                    event.key === "ArrowRight" || event.key === "ArrowDown"
                      ? 1
                      : event.key === "ArrowLeft" || event.key === "ArrowUp"
                        ? -1
                        : 0;
                  if (step === 0) return;
                  event.preventDefault();
                  const next = (index + step + accents.length) % accents.length;
                  const chosen = accents[next];
                  if (!chosen) return;
                  save({ accent: chosen.value });
                  // Move the focus with the choice; the cards are the group's only children.
                  const nextCard = event.currentTarget.parentElement?.children[next];
                  if (nextCard instanceof HTMLElement) nextCard.focus();
                }}
                className="look-option"
              >
                <span
                  aria-hidden
                  className="look-preview"
                  data-accent={item.value}
                  data-look={resolvedTheme}
                >
                  <span className="look-preview-pane" />
                  <span className="look-preview-action" />
                  <span className="look-preview-link" />
                </span>
                <span className="look-option-copy">
                  <span className="look-option-label">{item.label}</span>
                  <span className="look-option-hint">{item.hint}</span>
                </span>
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
