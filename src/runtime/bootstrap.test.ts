import { afterEach, expect, it, vi } from "vitest";
import { initializeNativeRuntime } from "./bootstrap";
import { nativePrimeRuntime } from "./native-runtime";

afterEach(() => nativePrimeRuntime.set(false));
it("never loads or recovers the Pi harness when native Prime owns the app", async () => {
  const loadLegacy = vi.fn();
  await initializeNativeRuntime({
    native: true,
    info: async () => ({ nativePrime: true }),
    loadLegacy,
  });
  expect(nativePrimeRuntime.get()).toBe(true);
  expect(loadLegacy).not.toHaveBeenCalled();
});
it("does not substitute a legacy engine when native setup cannot be resolved", async () => {
  const loadLegacy = vi.fn();
  await expect(
    initializeNativeRuntime({
      native: true,
      info: () => Promise.reject(new Error("setup unavailable")),
      loadLegacy,
    }),
  ).rejects.toThrow("setup unavailable");
  expect(loadLegacy).not.toHaveBeenCalled();
});
it("keeps legacy registration within builds that still select the legacy runtime", async () => {
  const loadLegacy = vi.fn().mockResolvedValue(undefined);
  await initializeNativeRuntime({
    native: true,
    info: async () => ({ nativePrime: false }),
    loadLegacy,
  });
  expect(loadLegacy).toHaveBeenCalledTimes(1);
  expect(nativePrimeRuntime.get()).toBe(false);
});

it("rejects an incompatible native contract without loading a legacy harness", async () => {
  const loadLegacy = vi.fn();
  await expect(
    initializeNativeRuntime({
      native: true,
      info: async () => ({ nativePrime: undefined as unknown as boolean }),
      loadLegacy,
    }),
  ).rejects.toThrow("incompatible");
  expect(loadLegacy).not.toHaveBeenCalled();
});
