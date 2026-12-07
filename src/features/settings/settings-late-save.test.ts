import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AppSettings, SettingsPatch } from "@/bindings";
import type * as SettingsWindow from "./settings-store";

/*
 * A write that outlives the window's timeout but still lands on disk ("late save"), while a second
 * write waits behind it. The fake backend mirrors `SettingsStore` in src-tauri/src/settings.rs:
 * one mutation lock, the value written to disk before the commit, and every commit broadcast to all
 * windows with a rising revision. Each "window" is its own instance of the settings module, as in
 * the app, where main and companion are separate webviews.
 */

type Window = typeof SettingsWindow;

class FakeBackend {
  disk: AppSettings;
  private revision = 0;
  private lock: Promise<void> = Promise.resolve();
  /** When set, the next disk write waits on it (a slow disk or a busy database). */
  stall: Promise<void> | null = null;
  readonly windows: Window[] = [];

  constructor(disk: AppSettings) {
    this.disk = { ...disk };
  }

  get = async (): Promise<AppSettings> => ({ ...this.disk });

  patch = (patch: SettingsPatch): Promise<AppSettings> => {
    const run = this.lock.then(async () => {
      const changes = Object.entries(patch).filter(([, value]) => value != null);
      const next = { ...this.disk, ...Object.fromEntries(changes) };
      const stall = this.stall;
      this.stall = null;
      if (stall) await stall;
      this.disk = next;
      const revision = ++this.revision;
      const committed = { ...this.disk };
      // Events travel on their own channel: deliver them after the command's own response, the
      // harder ordering for the windows.
      setTimeout(() => {
        for (const window of this.windows) window.acceptCommittedSettings(revision, committed);
      }, 5);
      return committed;
    });
    this.lock = run.then(
      () => undefined,
      () => undefined,
    );
    return run;
  };
}

let backend: FakeBackend;
vi.mock("@/lib/tauri", () => ({
  api: {
    getSettings: () => backend.get(),
    updateSettings: (patch: SettingsPatch) => backend.patch(patch),
  },
}));

/** Start the app: a backend over `disk` and two windows that have loaded their settings. */
async function launch(disk: AppSettings): Promise<[Window, Window]> {
  backend = new FakeBackend(disk);
  const windows: Window[] = [];
  for (let i = 0; i < 2; i++) {
    vi.resetModules();
    const window = await import("./settings-store");
    await window.loadSettings();
    windows.push(window);
  }
  backend.windows.push(...windows);
  return windows as [Window, Window];
}

const pick = (w: Window) => {
  const { theme, hideOnBlur, notifications } = w.settingsStore.get();
  return { theme, hideOnBlur, notifications };
};

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("a settings write that is saved after its timeout", () => {
  it.each([
    ["the same window", 0],
    ["the other window", 1],
  ] as const)(
    "ends with both windows on the saved value when the waiting write comes from %s",
    async (_label, writerOfB) => {
      const [main, companion] = await launch({ theme: "dark", hideOnBlur: false });
      const windows = [main, companion];

      let releaseA!: () => void;
      backend.stall = new Promise((r) => (releaseA = r));
      const a = main.updateSettings({ theme: "light" }, 50);
      const aTimedOut = expect(a).rejects.toThrow("Settings update timed out.");
      const b = windows[writerOfB]!.updateSettings({ hideOnBlur: true }, 5_000);

      // A passes its timeout; B is now at the backend, waiting behind A.
      await vi.advanceTimersByTimeAsync(60);
      await aTimedOut;

      // A lands late, then B.
      releaseA();
      await vi.advanceTimersByTimeAsync(20);
      await b;

      const saved = { theme: "light", hideOnBlur: true, notifications: true };
      expect(backend.disk).toMatchObject({ theme: "light", hideOnBlur: true });
      expect(pick(main)).toEqual(saved);
      expect(pick(companion)).toEqual(saved);

      // Restart: a new backend from the same disk, and freshly loaded windows.
      const [main2, companion2] = await launch(backend.disk);
      expect(pick(main2)).toEqual(saved);
      expect(pick(companion2)).toEqual(saved);
    },
  );

  it("shows a write made after the timeout at once, while the late one is still stuck at the backend", async () => {
    const [main] = await launch({ theme: "dark", accent: "midnight" });
    let releaseA!: () => void;
    backend.stall = new Promise((r) => (releaseA = r));
    const a = main.updateSettings({ theme: "light" }, 50);
    const aTimedOut = expect(a).rejects.toThrow("Settings update timed out.");
    await vi.advanceTimersByTimeAsync(60);
    await aTimedOut;
    expect(main.settingsStore.get().theme).toBe("dark");

    const b = main.updateSettings({ accent: "ember" }, 5_000);
    expect(main.settingsStore.get().accent).toBe("ember");

    releaseA();
    await vi.advanceTimersByTimeAsync(20);
    await b;
    expect(main.settingsStore.get()).toMatchObject({ theme: "light", accent: "ember" });
    expect(backend.disk).toMatchObject({ theme: "light", accent: "ember" });
  });

  it("keeps the later write when the late one changed the same setting", async () => {
    const [main, companion] = await launch({ theme: "dark" });
    let releaseA!: () => void;
    backend.stall = new Promise((r) => (releaseA = r));
    const a = main.updateSettings({ theme: "light" }, 50);
    const aTimedOut = expect(a).rejects.toThrow("Settings update timed out.");
    const b = companion.updateSettings({ theme: "system" }, 5_000);

    await vi.advanceTimersByTimeAsync(60);
    await aTimedOut;
    releaseA();
    await vi.advanceTimersByTimeAsync(20);
    await b;

    expect(backend.disk.theme).toBe("system");
    expect(main.settingsStore.get().theme).toBe("system");
    expect(companion.settingsStore.get().theme).toBe("system");
    const [main2, companion2] = await launch(backend.disk);
    expect(main2.settingsStore.get().theme).toBe("system");
    expect(companion2.settingsStore.get().theme).toBe("system");
  });
});
