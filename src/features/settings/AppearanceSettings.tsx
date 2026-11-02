import type { Theme } from "@/bindings";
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
export function AppearanceSettings() {
  const { theme } = useSettings();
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
      <GraphicsSettings />
    </div>
  );
}
