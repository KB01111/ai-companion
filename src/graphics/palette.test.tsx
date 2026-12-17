import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { DEFAULT_PALETTE, oklchToSrgb } from "@/lib/color";

import { useAuroraPalette, useBackgroundLook } from "./palette";
import { DEFAULT_LOOK } from "./performance/profile";

afterEach(() => {
  for (const n of [1, 2, 3]) document.documentElement.style.removeProperty(`--aurora-${n}`);
  document.documentElement.style.removeProperty("--bg-curtain");
  document.documentElement.style.removeProperty("--bg-rain");
});

describe("useBackgroundLook", () => {
  it("uses Midnight's look until the accent says otherwise, and clamps to 0..1", async () => {
    const { result } = renderHook(() => useBackgroundLook());
    expect(result.current).toEqual(DEFAULT_LOOK);
    await act(async () => {
      document.documentElement.style.setProperty("--bg-curtain", "3");
      document.documentElement.style.setProperty("--bg-rain", "-1");
      await Promise.resolve();
    });
    expect(result.current).toEqual({ curtain: 1, rain: 0 });
  });

  it("reads a preset that thins the rain, and follows a later accent switch", async () => {
    document.documentElement.style.setProperty("--bg-rain", "0.4");
    const { result } = renderHook(() => useBackgroundLook());
    expect(result.current.rain).toBe(0.4);

    await act(async () => {
      document.documentElement.style.setProperty("--bg-rain", "1");
      await Promise.resolve();
    });
    expect(result.current.rain).toBe(1);
  });
});

describe("useAuroraPalette", () => {
  it("falls back to the built-in ramp when the tokens are not defined", () => {
    const { result } = renderHook(() => useAuroraPalette());
    expect(result.current).toEqual(DEFAULT_PALETTE);
  });

  it("reads the aurora tokens and follows later changes (an accent switch)", async () => {
    document.documentElement.style.setProperty("--aurora-1", "oklch(0.72 0.12 195)");
    const { result } = renderHook(() => useAuroraPalette());
    expect(result.current[0]).toEqual(oklchToSrgb(0.72, 0.12, 195));
    expect(result.current[1]).toEqual(DEFAULT_PALETTE[1]);

    await act(async () => {
      document.documentElement.style.setProperty("--aurora-1", "#ff0000");
      document.documentElement.style.setProperty("--aurora-2", "oklch(0.66 0.2 350)");
      await Promise.resolve();
    });
    expect(result.current[0]).toEqual([1, 0, 0]);
    expect(result.current[1]).toEqual(oklchToSrgb(0.66, 0.2, 350));
  });

  it("keeps the same palette object when nothing changed, so renderers are not reconfigured", async () => {
    const { result } = renderHook(() => useAuroraPalette());
    const before = result.current;
    await act(async () => {
      document.documentElement.setAttribute("data-theme", "dark");
      await Promise.resolve();
    });
    expect(result.current).toBe(before);
    document.documentElement.removeAttribute("data-theme");
  });
});
