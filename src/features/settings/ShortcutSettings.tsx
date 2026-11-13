import { useEffect, useState } from "react";

import type { ShortcutStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Keys } from "@/features/shortcuts/Keys";
import { SHORTCUT_GROUPS } from "@/features/shortcuts/shortcuts";
import { openSettings } from "@/features/window-controls/window-state";
import { api } from "@/lib/tauri";

import { SettingsGroup } from "./SettingsGroup";
import { useSettings } from "./settings-store";

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex min-h-11 items-center justify-between gap-4 py-2 text-sm">
      <span>{label}</span>
      {children}
    </div>
  );
}

/** Every keyboard shortcut in one place, with the system-wide activation shortcut on top. */
export function ShortcutSettings() {
  const { shortcut } = useSettings();
  const [status, setStatus] = useState<ShortcutStatus | null>(null);
  useEffect(() => {
    let active = true;
    void api
      .getAppInfo()
      .then((info) => {
        if (active) setStatus(info.shortcut);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [shortcut]);
  // Before the status arrives the saved shortcut is the best answer; afterwards the status decides.
  const activation = status ? status.active : shortcut;
  return (
    <div className="space-y-6 pb-4">
      <SettingsGroup
        title="Anywhere in Windows"
        aside={
          <Button size="sm" variant="ghost" onClick={() => openSettings("general")}>
            Change
          </Button>
        }
      >
        <Row label="Show or hide the companion">
          {activation ? (
            <Keys keys={activation} />
          ) : (
            <span className="text-xs text-warning">No shortcut is active</span>
          )}
        </Row>
      </SettingsGroup>
      {SHORTCUT_GROUPS.map((group) => (
        <SettingsGroup key={group.title} title={group.title}>
          {group.items.map((item) => (
            <Row key={item.keys} label={item.label}>
              <Keys keys={item.keys} />
            </Row>
          ))}
        </SettingsGroup>
      ))}
      <p className="px-1 text-xs text-muted-foreground">
        Ctrl+N, Ctrl+K and Ctrl+L also work from the chat message field. Shortcuts leave other
        forms, text editors and open menus or dialogs alone.
      </p>
    </div>
  );
}
