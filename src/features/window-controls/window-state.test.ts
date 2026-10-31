import { beforeEach, describe, expect, it, vi } from "vitest";

const setPresentationCommand = vi.fn();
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
  settingsStore.set(DEFAULT_SETTINGS);
  settingsDialogStore.set({ open: false, section: "general" });
  noticeStore.set([]);
  setPresentationCommand.mockReset().mockResolvedValue(undefined);
});

describe("openSettings", () => {
  it("grows the compact window first: a dialog does not fit in the 120 px launcher", () => {
    settingsStore.set({ ...DEFAULT_SETTINGS, presentation: "compact" });
    openSettings("commands");
    expect(settingsDialogStore.get()).toEqual({ open: true, section: "commands" });
    expect(setPresentationCommand).toHaveBeenCalledWith("expanded");
    expect(settingsStore.get().presentation).toBe("expanded");
  });

  it("does not resize a window that is already expanded", () => {
    settingsStore.set({ ...DEFAULT_SETTINGS, presentation: "expanded" });
    openSettings();
    expect(setPresentationCommand).not.toHaveBeenCalled();
    expect(settingsDialogStore.get().open).toBe(true);
  });

  it("still opens the dialog, and says why, when the window could not be resized", async () => {
    setPresentationCommand.mockRejectedValue(new Error("window is gone"));
    openSettings();
    expect(settingsDialogStore.get().open).toBe(true);
    await vi.waitFor(() =>
      expect(noticeStore.get().map((n) => n.text)).toContain("window is gone"),
    );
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
  it("applies a change at once and rolls back when the backend refuses it", async () => {
    setPresentationCommand.mockRejectedValue(new Error("nope"));
    await expect(setPresentation("expanded")).rejects.toThrow("nope");
    expect(settingsStore.get().presentation).toBe("compact");
  });

  it("toggles between the two", async () => {
    await togglePresentation();
    expect(settingsStore.get().presentation).toBe("expanded");
    await togglePresentation();
    expect(settingsStore.get().presentation).toBe("compact");
  });
});

describe("isSettingsSection", () => {
  it("accepts only the dialog's real sections, so a model cannot open a section that does not exist", () => {
    for (const s of ["general", "providers", "commands", "graphics", "about"])
      expect(isSettingsSection(s)).toBe(true);
    for (const s of ["admin", "", undefined, null, 3]) expect(isSettingsSection(s)).toBe(false);
  });
});
