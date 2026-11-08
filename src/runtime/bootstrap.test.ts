import { afterEach, expect, it, vi } from "vitest";
import { initializeNativeRuntime } from "./bootstrap";
import { nativePrimeRuntime } from "./native-runtime";

afterEach(() => nativePrimeRuntime.set(false));

it("initializes the native Prime runtime", async () => {
  await initializeNativeRuntime({ native: true, info: async () => ({ nativePrime: true }) });
  expect(nativePrimeRuntime.get()).toBe(true);
});

it("does not substitute another engine when native setup fails", async () => {
  await expect(
    initializeNativeRuntime({
      native: true,
      info: async () => {
        throw new Error("setup unavailable");
      },
    }),
  ).rejects.toThrow("setup unavailable");
  expect(nativePrimeRuntime.get()).toBe(false);
});

it("rejects a build without Prime instead of registering a legacy loop", async () => {
  await expect(
    initializeNativeRuntime({
      native: true,
      info: async () => ({ nativePrime: false }),
    }),
  ).rejects.toThrow("Prime");
  expect(nativePrimeRuntime.get()).toBe(false);
});

it("clears stale readiness when native initialization fails", async () => {
  nativePrimeRuntime.set(true);
  await expect(
    initializeNativeRuntime({
      native: true,
      info: async () => {
        throw new Error("setup unavailable");
      },
    }),
  ).rejects.toThrow("setup unavailable");
  expect(nativePrimeRuntime.get()).toBe(false);
});

it("rejects an incompatible native contract", async () => {
  await expect(
    initializeNativeRuntime({
      native: true,
      info: async () => ({ nativePrime: undefined as unknown as boolean }),
    }),
  ).rejects.toThrow("incompatible");
});

it("keeps a browser preview independent of native initialization", async () => {
  const info = vi.fn();
  await initializeNativeRuntime({ native: false, info });
  expect(info).not.toHaveBeenCalled();
  expect(nativePrimeRuntime.get()).toBe(false);
});
