import { beforeEach, describe, expect, it, vi } from "vitest";

const setPresentationCommand = vi.fn();
const role = vi.hoisted(() => ({ current: "main" }));
vi.mock("./window-role", () => ({ windowRole: () => role.current }));
vi.mock("@/lib/tauri", () => ({
  api: {
    setPresentation: (mode: unknown) => setPresentationCommand(mode),
    updateSettings: vi.fn(),
  },
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
vi.mock("@/bindings", () => ({ events: {} }));

import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";
import { noticeStore } from "@/features/notices/notice-store";

import {
  closeSettings,
  isSettingsSection,
  openSettings,
  setPresentation,
  settingsDialogStore,
  togglePresentation,
} from "./window-state";

beforeEach(() => {
  role.current = "main";
  settingsStore.set(DEFAULT_SETTINGS);
  settingsDialogStore.set({ open: false, section: "general" });
  noticeStore.set([]);
  setPresentationCommand.mockReset().mockResolvedValue(undefined);
});

describe("openSettings", () => {
  it("opens settings directly in the chat panel without changing its size", () => {
    settingsStore.set({ ...DEFAULT_SETTINGS, presentation: "panel" });
    openSettings("commands");
    expect(settingsDialogStore.get()).toEqual({ open: true, section: "commands" });
    expect(setPresentationCommand).not.toHaveBeenCalled();
    expect(settingsStore.get().presentation).toBe("panel");
  });

  it("does not resize a window that is already expanded", () => {
    settingsStore.set({ ...DEFAULT_SETTINGS, presentation: "expanded" });
    openSettings();
    expect(setPresentationCommand).not.toHaveBeenCalled();
    expect(settingsDialogStore.get().open).toBe(true);
  });

  it("closes without touching the window", () => {
    settingsStore.set({ ...DEFAULT_SETTINGS, presentation: "expanded" });
    openSettings();
    closeSettings();
    expect(settingsDialogStore.get().open).toBe(false);
    expect(setPresentationCommand).not.toHaveBeenCalled();
  });
});

describe("presentation", () => {
  beforeEach(() => {
    role.current = "companion";
  });
  it("ignores legacy panel mode changes in main", async () => {
    role.current = "main";
    settingsStore.set({ ...DEFAULT_SETTINGS, presentation: "expanded" });
    await setPresentation("panel");
    expect(settingsStore.get().presentation).toBe("expanded");
    expect(setPresentationCommand).not.toHaveBeenCalled();
  });
  it("applies a change at once and rolls back when the backend refuses it", async () => {
    setPresentationCommand.mockRejectedValue(new Error("nope"));
    await expect(setPresentation("expanded")).rejects.toThrow("nope");
    expect(settingsStore.get().presentation).toBe("panel");
  });

  it("toggles between the two", async () => {
    await togglePresentation();
    expect(settingsStore.get().presentation).toBe("expanded");
    await togglePresentation();
    expect(settingsStore.get().presentation).toBe("panel");
  });
});

describe("isSettingsSection", () => {
  it("accepts only the dialog's real sections, so a model cannot open a section that does not exist", () => {
    for (const s of [
      "general",
      "plugins",
      "knowledge",
      "providers",
      "commands",
      "graphics",
      "about",
    ])
      expect(isSettingsSection(s)).toBe(true);
    for (const s of ["admin", "", undefined, null, 3]) expect(isSettingsSection(s)).toBe(false);
  });
});
