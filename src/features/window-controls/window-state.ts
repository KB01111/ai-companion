import { useEffect, useLayoutEffect, useRef } from "react";

import { events } from "@/bindings";
import { Store, useStore } from "@/lib/store";
import { api, errorMessage } from "@/lib/tauri";
import { notify } from "@/features/notices/notice-store";
import {
  serializeSettingsMutation,
  settingsStore,
  updateSettings,
} from "@/features/settings/settings-store";
import type { Navigate, Presentation } from "@/bindings";
import { nativeEventWindow, windowRole } from "./window-role";

/** Visibility belongs to this webview only; its renderer sleeps independently of the other window. */
export const visibilityStore = new Store<boolean>(false);

export interface SettingsDialogState {
  open: boolean;
  section: SettingsSection;
}
const SETTINGS_SECTIONS = [
  "general",
  "agent",
  "plugins",
  "knowledge",
  "providers",
  "commands",
  "tools",
  "graphics",
  "shortcuts",
  "data",
  "about",
] as const;
export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];

export function isSettingsSection(value: unknown): value is SettingsSection {
  return typeof value === "string" && (SETTINGS_SECTIONS as readonly string[]).includes(value);
}
export const settingsDialogStore = new Store<SettingsDialogState>({
  open: false,
  section: "general",
});

export function openSettings(section: SettingsDialogState["section"] = "general"): void {
  if (windowRole() === "companion") {
    void api
      .showMain({ target: "settings", section })
      .catch((error: unknown) => notify("info", errorMessage(error)));
    return;
  }
  settingsDialogStore.set({ open: true, section });
}

export function hideCurrentWindow(): Promise<unknown> {
  return windowRole() === "main" ? api.controlMain("hide") : api.hideCompanion();
}

export const minimizeMain = () => api.controlMain("minimize");
export const maximizeMain = () => api.controlMain("maximize");
export const restoreMain = () => api.controlMain("restore");

/** The six Windows 11 snap zones `control_main` accepts: both halves and the four corners. */
export const SNAP_ZONES = [
  "snapLeft",
  "snapRight",
  "snapTopLeft",
  "snapTopRight",
  "snapBottomLeft",
  "snapBottomRight",
] as const;
export type SnapZone = (typeof SNAP_ZONES)[number];

/** Move the main window into one snap zone (the flyout on the maximize button). */
export const snapMain = (zone: SnapZone): Promise<null> => api.controlMain(zone);

export function closeSettings(): void {
  settingsDialogStore.update((s) => ({ ...s, open: false }));
}

export function useSettingsDialog(): SettingsDialogState {
  return useStore(settingsDialogStore);
}

export function useWindowVisible(): boolean {
  return useStore(visibilityStore);
}

export function setPresentation(mode: Presentation): Promise<void> {
  if (windowRole() === "main") return Promise.resolve();
  return serializeSettingsMutation(() => persistPresentation(mode));
}

async function persistPresentation(mode: Presentation): Promise<void> {
  const previous = settingsStore.get().presentation;
  settingsStore.update((s) => ({ ...s, presentation: mode }));
  try {
    await api.setPresentation(mode);
  } catch (error) {
    // Roll back to what the backend says is true.
    settingsStore.update((s) => ({
      ...s,
      presentation: previous,
    }));
    throw error;
  }
}

export function togglePresentation(): Promise<void> {
  return setPresentation(settingsStore.get().presentation === "panel" ? "expanded" : "panel");
}

export function toggleAlwaysOnTop(): Promise<unknown> {
  return updateSettings({ alwaysOnTop: !settingsStore.get().alwaysOnTop });
}

/**
 * Keeps UI state in step with the native window: visibility (also reported by the webview's own
 * page-visibility signal) and presentation changes triggered from the tray or the backend.
 */
export function useWindowEvents(handlers: { onNavigate: (navigation: Navigate) => void }): void {
  const onNavigate = useRef(handlers.onNavigate);
  useLayoutEffect(() => {
    onNavigate.current = handlers.onNavigate;
  }, [handlers.onNavigate]);
  useEffect(() => {
    const unlisten: Array<() => void> = [];
    let cancelled = false;
    const track = (pending: Promise<() => void>) => {
      return pending.then((fn) => {
        if (cancelled) fn();
        else unlisten.push(fn);
      });
    };

    const visibility = track(
      events.visibilityChanged(nativeEventWindow()).listen((e) => {
        visibilityStore.set(e.payload.visible);
        document.documentElement.dataset.windowVisible = String(e.payload.visible);
        // Raising an already-visible window must focus the composer too.
        if (e.payload.visible && e.payload.focus_composer)
          document.querySelector<HTMLTextAreaElement>(".aui-composer-input")?.focus();
      }),
    );
    const presentation = track(
      events
        .presentationChanged(nativeEventWindow())
        .listen((e) => settingsStore.update((s) => ({ ...s, presentation: e.payload.mode }))),
    );
    const navigation = track(
      events.navigate(nativeEventWindow()).listen((e) => onNavigate.current(e.payload)),
    );
    // Native show readiness also covers error screens; functional navigation needs installed listeners.
    void Promise.all([visibility, presentation, navigation])
      .then(() => {
        if (!cancelled) return api.setNavigationReady(true);
      })
      .catch((error: unknown) => notify("info", errorMessage(error)));

    const onDomVisibility = () => {
      if (document.hidden) {
        visibilityStore.set(false);
        document.documentElement.dataset.windowVisible = "false";
      }
    };
    document.addEventListener("visibilitychange", onDomVisibility);

    return () => {
      cancelled = true;
      void api.setNavigationReady(false).catch(() => undefined);
      unlisten.forEach((fn) => fn());
      document.removeEventListener("visibilitychange", onDomVisibility);
    };
  }, []);
}
