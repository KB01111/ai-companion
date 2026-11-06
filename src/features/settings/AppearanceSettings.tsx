import type { Accent, Theme } from "@/bindings";
import { Button } from "@/components/ui/button";
import { notify } from "@/features/notices/notice-store";
import { errorMessage } from "@/lib/tauri";
import { Field } from "./Field";
import { GraphicsSettings } from "./GraphicsSettings";
import { updateSettings, useSettings } from "./settings-store";
const themes: readonly { value: Theme; label: string }[] = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
  { value: "system", label: "System" },
];
/** Swatches are painted from each preset's own aurora colours (the same values as tokens.css). */
const accents: readonly { value: Accent; label: string; swatch: string }[] = [
  { value: "aurora", label: "Aurora", swatch: "oklch(0.72 0.12 195), oklch(0.66 0.15 265)" },
  { value: "ember", label: "Ember", swatch: "oklch(0.8 0.14 85), oklch(0.7 0.18 45)" },
  { value: "forest", label: "Forest", swatch: "oklch(0.82 0.15 150), oklch(0.72 0.12 195)" },
  { value: "rose", label: "Rose", swatch: "oklch(0.78 0.13 25), oklch(0.67 0.2 350)" },
  { value: "graphite", label: "Graphite", swatch: "oklch(0.8 0.02 240), oklch(0.68 0.03 262)" },
];
export function AppearanceSettings() {
  const { theme, accent, textSize } = useSettings();
  return (
    <div>
      <Field id="theme" label="Theme">
        <div
          role="radiogroup"
          aria-label="Theme"
          className="inline-flex gap-1 rounded-xl border bg-card p-1"
        >
          {themes.map((item) => (
            <Button
              key={item.value}
              role="radio"
              aria-checked={theme === item.value}
              variant={theme === item.value ? "secondary" : "ghost"}
              size="sm"
              onClick={() =>
                void updateSettings({ theme: item.value }).catch((e: unknown) =>
                  notify("error", errorMessage(e)),
                )
              }
            >
              {item.label}
            </Button>
          ))}
        </div>
      </Field>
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
              onClick={() =>
                void updateSettings({ accent: item.value }).catch((e: unknown) =>
                  notify("error", errorMessage(e)),
                )
              }
              className="focus-visible:ring-ring/60 flex items-center gap-2 rounded-xl border bg-card px-2.5 py-1.5 text-xs transition-colors outline-none focus-visible:ring-2 aria-checked:border-foreground/40 aria-checked:bg-secondary"
            >
              <span
                aria-hidden
                className="size-4 rounded-full"
                style={{ background: `linear-gradient(135deg, ${item.swatch})` }}
              />
              {item.label}
            </button>
          ))}
        </div>
      </Field>
      <Field id="text-size" label="Chat text size">
        <select
          id="text-size"
          className="rounded-lg border bg-background p-2 text-sm"
          value={textSize}
          onChange={(e) =>
            void updateSettings({ textSize: Number(e.target.value) }).catch((e: unknown) =>
              notify("error", errorMessage(e)),
            )
          }
        >
          <option value={0}>Default</option>
          {[12, 14, 16, 18, 20].map((size) => (
            <option key={size} value={size}>
              {size}px
            </option>
          ))}
        </select>
      </Field>
      <GraphicsSettings />
    </div>
  );
}
