import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { useEffect, useState } from "react";

import type { ShortcutStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";
import { cn } from "@/lib/utils";

import { SettingsGroup } from "./SettingsGroup";
import { Field } from "./Field";
import {
  serializeSettingsMutation,
  settingsStore,
  normalizeSettings,
  updateSettings,
  useSettings,
} from "./settings-store";

async function safe(action: Promise<unknown>): Promise<void> {
  try {
    await action;
  } catch (error) {
    notify("error", errorMessage(error));
  }
}

function ShortcutField() {
  const { shortcut } = useSettings();
  const [value, setValue] = useState(shortcut);
  const [seenShortcut, setSeenShortcut] = useState(shortcut);
  const [status, setStatus] = useState<ShortcutStatus | null>(null);
  const [error, setError] = useState<string>();

  useEffect(() => {
    void api
      .getAppInfo()
      .then((info) => setStatus(info.shortcut))
      .catch((e: unknown) => setError(errorMessage(e)));
  }, []);
  if (seenShortcut !== shortcut) {
    // The saved shortcut changed underneath the field (applied, or fell back): show the new one.
    setSeenShortcut(shortcut);
    setValue(shortcut);
  }

  async function apply() {
    setError(undefined);
    try {
      const next = await serializeSettingsMutation(async () => {
        const status = await api.setShortcut(value.trim());
        settingsStore.set(normalizeSettings(await api.getSettings()));
        return status;
      });
      setStatus(next);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  const conflict = status?.conflict;
  return (
    <Field
      id="shortcut"
      label="Activation shortcut"
      hint="Press this from any app to show or hide the companion. Alt+Space is often taken by PowerToys Run."
    >
      <div className="flex gap-2">
        <Input
          id="shortcut"
          value={value}
          onChange={(e) => setValue(e.target.value)}
          className="h-8 font-mono text-sm"
        />
        <Button
          size="sm"
          onClick={() => void apply()}
          disabled={value.trim() === "" || value.trim() === status?.active}
        >
          Apply
        </Button>
      </div>
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
      {status && (
        <p className={cn("text-xs", conflict ? "text-warning" : "text-muted-foreground")}>
          {status.active
            ? conflict
              ? `${status.requested} is in use by another app, so ${status.active} is active instead.`
              : `Active: ${status.active}`
            : `No shortcut is active: ${conflict ?? "registration failed"}. Choose another combination above.`}
        </p>
      )}
    </Field>
  );
}

export function GeneralSettings() {
  const s = useSettings();
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [instructions, setInstructions] = useState(s.customInstructions);

  useEffect(() => {
    void isEnabled()
      .then(setAutostart)
      .catch(() => setAutostart(false));
  }, []);

  return (
    <div className="space-y-6 pb-4">
      <SettingsGroup
        title="Companion"
        aside={
          <Button size="sm" variant="outline" onClick={() => void safe(api.showCompanion())}>
            Show companion
          </Button>
        }
      >
        <ShortcutField />

        <Field
          id="companion-dot"
          label="Keep the floating pill on screen"
          hint="Drag the pill to move it. Open chat or recent conversations, or hide the pill until you use the shortcut again."
          control={
            <Switch
              id="companion-dot"
              checked={s.companionDot}
              onCheckedChange={(v) => void safe(updateSettings({ companionDot: v }))}
            />
          }
        />
        <Field
          id="always-on-top"
          label="Keep the companion on top"
          control={
            <Switch
              id="always-on-top"
              checked={s.alwaysOnTop}
              onCheckedChange={(v) => void safe(updateSettings({ alwaysOnTop: v }))}
            />
          }
        />
        <Field
          id="hide-on-blur"
          label="Hide the companion when I click elsewhere"
          hint="The full workspace stays open. Menus and native dialogs keep the companion visible."
          control={
            <Switch
              id="hide-on-blur"
              checked={s.hideOnBlur}
              onCheckedChange={(v) => void safe(updateSettings({ hideOnBlur: v }))}
            />
          }
        />
      </SettingsGroup>
      <SettingsGroup title="Windows and startup">
        <Field
          id="notifications"
          label="Notifications"
          hint="Only when the window is not in front: a finished reply, an approval request, a failure. Never during games or presentations."
          control={
            <Switch
              id="notifications"
              checked={s.notifications}
              onCheckedChange={(v) => void safe(updateSettings({ notifications: v }))}
            />
          }
        />
        <Field
          id="autostart"
          label="Start with Windows"
          hint="Starts quietly in the tray."
          control={
            <Switch
              id="autostart"
              checked={autostart === true}
              disabled={autostart === null}
              onCheckedChange={(v) =>
                void safe((v ? enable() : disable()).then(() => setAutostart(v)))
              }
            />
          }
        />
        <Field
          id="auto-update-check"
          label="Check for updates on startup"
          hint="Looks for signed updates from Helios's private feed each start."
          control={
            <Switch
              id="auto-update-check"
              checked={s.autoUpdateCheck}
              onCheckedChange={(v) => void safe(updateSettings({ autoUpdateCheck: v }))}
            />
          }
        />
      </SettingsGroup>
      <SettingsGroup title="Chat defaults">
        <Field
          id="instructions"
          label="Custom instructions"
          hint="Added to every conversation. Up to 4000 characters."
        >
          <Textarea
            id="instructions"
            value={instructions}
            rows={4}
            maxLength={4000}
            placeholder="For example: answer concisely and prefer metric units."
            onChange={(e) => setInstructions(e.target.value)}
            onBlur={() => {
              if (instructions !== s.customInstructions)
                void safe(updateSettings({ customInstructions: instructions }));
            }}
          />
        </Field>
      </SettingsGroup>
    </div>
  );
}
