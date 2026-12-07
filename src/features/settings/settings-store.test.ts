import { beforeEach, describe, expect, it, vi } from "vitest";

import type { AppSettings } from "@/bindings";

const getSettings = vi.fn();
const updateSettingsCommand = vi.fn();
vi.mock("@/lib/tauri", () => ({
  api: {
    getSettings: () => getSettings(),
    updateSettings: (patch: unknown) => updateSettingsCommand(patch),
  },
}));

import {
  DEFAULT_SETTINGS,
  loadSettings,
  normalizeSettings,
  settingsStore,
  updateSettings,
  acceptCommittedSettings,
} from "./settings-store";

beforeEach(() => {
  settingsStore.set(DEFAULT_SETTINGS);
  getSettings.mockReset();
  updateSettingsCommand.mockReset();
});

describe("normalizeSettings", () => {
  it("seeds only main from the legacy conversation and preserves separate selections", () => {
    expect(normalizeSettings({ lastConversationId: "legacy" })).toMatchObject({
      lastMainConversationId: "legacy",
      lastCompanionConversationId: null,
    });
    expect(
      normalizeSettings({
        lastConversationId: "legacy",
        lastMainConversationId: null,
        lastCompanionConversationId: "small",
      }),
    ).toMatchObject({
      lastMainConversationId: null,
      lastCompanionConversationId: "small",
    });
  });
  it("fills everything the backend left out with the defaults", () => {
    expect(normalizeSettings({})).toEqual(DEFAULT_SETTINGS);
  });

  it("keeps what the backend sent, including the sandbox preferences", () => {
    const raw: AppSettings = {
      theme: "light",
      graphicsEnabled: false,
      sandboxEnabled: false,
      sandboxBackend: "isolationSession",
      lastConversationId: "c9",
      expandedWidth: 700,
    };
    expect(normalizeSettings(raw)).toMatchObject({
      theme: "light",
      graphicsEnabled: false,
      sandboxEnabled: false,
      sandboxBackend: "isolationSession",
      lastConversationId: "c9",
      expandedWidth: 700,
      graphicsProfile: DEFAULT_SETTINGS.graphicsProfile,
    });
  });

  it("defaults the max frame rate to Auto and carries a stored choice through", () => {
    expect(DEFAULT_SETTINGS.maxFps).toBe(0);
    expect(normalizeSettings({}).maxFps).toBe(0);
    expect(normalizeSettings({ maxFps: 144 }).maxFps).toBe(144);
  });

  it("defaults the sandbox to on, in the container that enforces a policy", () => {
    expect(DEFAULT_SETTINGS.sandboxEnabled).toBe(true);
    expect(DEFAULT_SETTINGS.sandboxBackend).toBe("processContainer");
  });
});

describe("settings persistence", () => {
  it("restores the sidebar preference after a save and reload", async () => {
    updateSettingsCommand.mockResolvedValue({ sidebarCollapsed: true });
    await updateSettings({ sidebarCollapsed: true });
    expect(settingsStore.get().sidebarCollapsed).toBe(true);
    settingsStore.set(DEFAULT_SETTINGS);
    getSettings.mockResolvedValue({ sidebarCollapsed: true });
    await loadSettings();
    expect(settingsStore.get().sidebarCollapsed).toBe(true);
    expect(updateSettingsCommand).toHaveBeenCalledWith({ sidebarCollapsed: true });
  });
  it("keeps a newer committed settings event when an older save response arrives", async () => {
    let finish!: (settings: AppSettings) => void;
    updateSettingsCommand.mockReturnValue(
      new Promise<AppSettings>((resolve) => {
        finish = resolve;
      }),
    );
    const pending = updateSettings({ theme: "light" });
    acceptCommittedSettings(100, { theme: "system", hideOnBlur: true });
    finish({ theme: "light", hideOnBlur: false });
    await pending;
    expect(settingsStore.get()).toMatchObject({ theme: "system", hideOnBlur: true });
    acceptCommittedSettings(99, { theme: "dark" });
    expect(settingsStore.get().theme).toBe("system");
  });
  it("serializes mutations so a failed earlier save cannot erase a later change", async () => {
    let rejectFirst!: (reason: Error) => void;
    updateSettingsCommand
      .mockImplementationOnce(
        () =>
          new Promise((_resolve, reject) => {
            rejectFirst = reject;
          }),
      )
      .mockResolvedValueOnce({ theme: "dark", hideOnBlur: true });
    const first = updateSettings({ theme: "light" });
    const failed = expect(first).rejects.toThrow("disk full");
    const second = updateSettings({ hideOnBlur: true });
    expect(updateSettingsCommand).toHaveBeenCalledTimes(1);
    rejectFirst(new Error("disk full"));
    await failed;
    await second;
    expect(settingsStore.get()).toMatchObject({ theme: "dark", hideOnBlur: true });
  });
  it("loads from the backend", async () => {
    getSettings.mockResolvedValue({ theme: "system", hideOnBlur: true });
    const loaded = await loadSettings();
    expect(loaded).toMatchObject({ theme: "system", hideOnBlur: true });
    expect(settingsStore.get()).toBe(loaded);
  });

  it("applies a change at once, then settles on what the backend actually stored", async () => {
    let release!: (value: AppSettings) => void;
    updateSettingsCommand.mockReturnValue(new Promise<AppSettings>((r) => (release = r)));

    const pending = updateSettings({ auroraIntensity: 9 });
    expect(settingsStore.get().auroraIntensity).toBe(9); // optimistic
    release({ auroraIntensity: 1 }); // the backend clamps
    await pending;
    expect(settingsStore.get().auroraIntensity).toBe(1);
    expect(updateSettingsCommand).toHaveBeenCalledWith({ auroraIntensity: 9 });
  });

  it("rolls back and reports the error when the backend refuses a change", async () => {
    settingsStore.set({ ...DEFAULT_SETTINGS, theme: "dark" });
    updateSettingsCommand.mockRejectedValue(new Error("invalid"));
    await expect(updateSettings({ theme: "light" })).rejects.toThrow("invalid");
    expect(settingsStore.get().theme).toBe("dark");
  });

  it("ignores null and undefined in a patch when applying it optimistically", async () => {
    updateSettingsCommand.mockResolvedValue({});
    const pending = updateSettings({ theme: null, hideOnBlur: undefined, notifications: false });
    expect(settingsStore.get().theme).toBe(DEFAULT_SETTINGS.theme);
    expect(settingsStore.get().notifications).toBe(false);
    await pending;
  });

  it("times out a hung settings write, rolls back optimistic state, and lets queued writes proceed", async () => {
    vi.useFakeTimers();
    try {
      settingsStore.set({ ...DEFAULT_SETTINGS, theme: "dark" });
      updateSettingsCommand
        .mockImplementationOnce(() => new Promise(() => undefined))
        .mockResolvedValueOnce({ theme: "dark", hideOnBlur: true });

      const hung = updateSettings({ theme: "light" }, 50);
      const hungExpectation = expect(hung).rejects.toThrow("Settings update timed out.");
      expect(settingsStore.get().theme).toBe("light");

      const followUp = updateSettings({ hideOnBlur: true }, 50);
      await vi.advanceTimersByTimeAsync(60);

      await hungExpectation;
      await followUp;
      expect(settingsStore.get()).toMatchObject({ theme: "dark", hideOnBlur: true });
      expect(updateSettingsCommand).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });
});
