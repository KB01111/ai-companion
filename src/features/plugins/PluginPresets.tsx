import { useAui } from "@assistant-ui/react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { api } from "@/lib/tauri";
import { PLUGINS_CHANGED } from "./events";
import type { InstalledPlugin } from "@/bindings";

/**
 * Composer menu listing prompt presets that came from enabled plugins' slash commands. Choosing one
 * only puts editable text in the composer; nothing is sent or run until the user sends it.
 */
export function PluginPresets() {
  const aui = useAui();
  const [plugins, setPlugins] = useState<InstalledPlugin[]>([]);
  const [open, setOpen] = useState(false);
  // Reload on mount, whenever Settings installs/changes a plugin, and when the window regains focus.
  useEffect(() => {
    let alive = true;
    const load = () => {
      api
        .pluginState()
        .then((list) => alive && setPlugins(list.filter((p) => p.enabled && p.presets.length > 0)))
        .catch(() => undefined);
    };
    load();
    window.addEventListener(PLUGINS_CHANGED, load);
    window.addEventListener("focus", load);
    return () => {
      alive = false;
      window.removeEventListener(PLUGINS_CHANGED, load);
      window.removeEventListener("focus", load);
    };
  }, []);
  if (plugins.length === 0) return null;
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="h-7 rounded-full px-2.5 text-xs text-muted-foreground"
          aria-label="Plugin prompts"
        >
          Prompts
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="max-h-80 w-80 space-y-2 overflow-y-auto">
        {plugins.map((p) => (
          <div key={p.id}>
            <p className="px-1 text-caption font-medium text-muted-foreground uppercase">
              {p.name}
            </p>
            {p.presets.map((preset) => (
              <button
                key={preset.name}
                type="button"
                className="block w-full rounded px-2 py-1.5 text-left text-xs hover:bg-accent"
                onClick={() => {
                  aui.composer().setText(preset.body);
                  setOpen(false);
                }}
              >
                <span className="font-medium">
                  {preset.name}
                  {preset.argumentHint ? ` ${preset.argumentHint}` : ""}
                </span>
                {preset.description && (
                  <span className="block text-muted-foreground">{preset.description}</span>
                )}
              </button>
            ))}
          </div>
        ))}
      </PopoverContent>
    </Popover>
  );
}
