import { useEffect, useMemo, useState } from "react";

import type { PermissionLevel, ToolInfo } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { toolLabel } from "@/components/chat/tool-labels";
import { notify } from "@/features/notices/notice-store";
import { openSettings } from "@/features/window-controls/window-state";
import { api, errorMessage } from "@/lib/tauri";

import { SettingsGroup } from "./SettingsGroup";
import { settingsStore, updateSettings, useSettings } from "./settings-store";

const GROUPS: readonly { permission: PermissionLevel; title: string; description: string }[] = [
  {
    permission: "read",
    title: "Runs without asking",
    description: "Looks things up. Cannot change files, settings or anything outside the app.",
  },
  {
    permission: "write",
    title: "Asks you first",
    description: "Changes something, so every use waits for your approval.",
  },
];

/** What the assistant can do: the built-in tools and whether each one needs an approval. */
export function ToolSettings() {
  const [tools, setTools] = useState<ToolInfo[] | null>(null);
  const [error, setError] = useState<string>();
  const [query, setQuery] = useState("");
  const [attempt, setAttempt] = useState(0);
  const { disabledTools } = useSettings();
  const setEnabled = (name: string, enabled: boolean) => {
    const current = settingsStore.get().disabledTools;
    const next = enabled
      ? current.filter((item) => item !== name)
      : Array.from(new Set([...current, name]));
    void updateSettings({ disabledTools: next }).catch((e: unknown) =>
      notify("error", errorMessage(e)),
    );
  };
  useEffect(() => {
    let active = true;
    void Promise.resolve()
      .then(() => api.listTools())
      .then((value) => {
        if (!active) return;
        setTools(value);
        setError(undefined);
      })
      .catch((e: unknown) => {
        if (active) setError(errorMessage(e));
      });
    return () => {
      active = false;
    };
  }, [attempt]);
  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!tools || !needle) return tools ?? [];
    return tools.filter((tool) =>
      [tool.name, toolLabel(tool.name), tool.description].some((text) =>
        text.toLowerCase().includes(needle),
      ),
    );
  }, [tools, query]);

  if (error)
    return (
      <div className="space-y-2 py-3">
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
        <Button size="sm" variant="outline" onClick={() => setAttempt((n) => n + 1)}>
          Try again
        </Button>
      </div>
    );
  if (!tools)
    return (
      <p role="status" className="py-3 text-sm text-muted-foreground">
        Loading tools…
      </p>
    );
  return (
    <div className="space-y-6 pb-4">
      <Input
        type="search"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder={`Search ${tools.length} tools`}
        aria-label="Search tools"
        className="h-9"
      />
      {GROUPS.map((group) => {
        const items = shown.filter((tool) => tool.permission === group.permission);
        if (items.length === 0) return null;
        return (
          <SettingsGroup
            key={group.permission}
            title={group.title}
            description={group.description}
            aside={<span className="setting-value text-center text-xs">{items.length}</span>}
          >
            {items.map((tool) => (
              <div key={tool.name} className="flex items-start gap-3 py-3">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
                    <span className="text-sm font-medium">{toolLabel(tool.name)}</span>
                    <code className="text-caption text-muted-foreground">{tool.name}</code>
                  </div>
                  <p className="mt-0.5 text-xs leading-5 text-muted-foreground">
                    {tool.description}
                  </p>
                </div>
                <Switch
                  className="mt-0.5 shrink-0"
                  aria-label={`Offer ${toolLabel(tool.name)} to the assistant`}
                  checked={!disabledTools.includes(tool.name)}
                  onCheckedChange={(enabled) => setEnabled(tool.name, enabled)}
                />
              </div>
            ))}
          </SettingsGroup>
        );
      })}
      {shown.length === 0 && (
        <p className="py-3 text-sm text-muted-foreground">No tool matches “{query.trim()}”.</p>
      )}
      <p className="px-1 text-xs text-muted-foreground">
        Switched-off tools are never offered, from the next run on. Which of the others a chat is
        offered depends on its profile, its workspace folder and the services you have connected.
        Plugins and connectors add their own tools.{" "}
        <button
          type="button"
          className="text-link underline-offset-2 hover:underline"
          onClick={() => openSettings("plugins")}
        >
          Manage plugins
        </button>
        {" · "}
        <button
          type="button"
          className="text-link underline-offset-2 hover:underline"
          onClick={() => openSettings("commands")}
        >
          Command sandbox
        </button>
      </p>
    </div>
  );
}
