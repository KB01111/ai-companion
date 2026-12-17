import { describe, expect, it } from "vitest";

import {
  DEFAULT_LOOK,
  effectiveFps,
  IDLE_FPS,
  IDLE_SETTLE,
  PROFILES,
  rendererConfig,
} from "./profile";

describe("graphics profiles", () => {
  it("scales frame rate and resolution down from Ultra to Eco", () => {
    expect(PROFILES.ultra.fps).toBe(240);
    expect(PROFILES.high.fps).toBe(120);
    expect(PROFILES.balanced.fps).toBe(60);
    expect(PROFILES.eco.fps).toBe(30);
    const scales = [PROFILES.ultra, PROFILES.high, PROFILES.balanced, PROFILES.eco].map(
      (p) => p.scale,
    );
    expect(scales).toEqual([...scales].sort((a, b) => b - a));
  });
});

describe("rendererConfig", () => {
  const base = {
    profile: "high" as const,
    intensity: 0.6,
    reducedMotion: false,
    light: false,
  };

  it("derives the frame cap and render scale from the applied profile", () => {
    expect(rendererConfig(base)).toMatchObject({
      targetFps: 120,
      resolutionScale: 0.65,
      appliedProfile: "high",
      intensity: 0.6,
    });
  });

  it("renders at most one frame per second when the user prefers reduced motion", () => {
    expect(rendererConfig({ ...base, reducedMotion: true })).toMatchObject({
      targetFps: 1,
      reducedMotion: true,
    });
  });

  it("clamps intensity into 0..1", () => {
    expect(rendererConfig({ ...base, intensity: 7 }).intensity).toBe(1);
    expect(rendererConfig({ ...base, intensity: -2 }).intensity).toBe(0);
  });

  it.each([
    ["ultra", 240, 0.75],
    ["high", 120, 0.65],
    ["balanced", 60, 0.55],
    ["eco", 30, 0.4],
  ] as const)(
    "applies the selected %s frame cap and resolution",
    (profile, targetFps, resolutionScale) => {
      expect(rendererConfig({ ...base, profile })).toMatchObject({
        appliedProfile: profile,
        targetFps,
        resolutionScale,
      });
    },
  );

  it("lets an explicit max frame rate override the profile's cap", () => {
    expect(rendererConfig({ ...base, profile: "balanced", maxFps: 144 }).targetFps).toBe(144);
    expect(rendererConfig({ ...base, profile: "ultra", maxFps: 30 }).targetFps).toBe(30);
    // Resolution still follows the quality profile.
    expect(rendererConfig({ ...base, profile: "eco", maxFps: 120 }).resolutionScale).toBe(0.4);
  });

  it("follows the profile when the max frame rate is Auto (0)", () => {
    expect(rendererConfig({ ...base, maxFps: 0 }).targetFps).toBe(120);
  });

  it("drops to a low idle rate, but never raises a lower cap", () => {
    expect(rendererConfig({ ...base, idle: true }).targetFps).toBe(IDLE_FPS);
    expect(rendererConfig({ ...base, maxFps: 10, idle: true }).targetFps).toBe(10);
    expect(effectiveFps(60, 0, true)).toBe(IDLE_FPS);
  });

  it("settles the rain in an idle window and restores it on activity", () => {
    expect(rendererConfig(base).settle).toBe(1);
    expect(rendererConfig({ ...base, idle: true }).settle).toBe(IDLE_SETTLE);
    // A still picture is never drawn at a settled strength.
    expect(rendererConfig({ ...base, idle: true, reducedMotion: true }).settle).toBe(1);
  });

  it("carries the accent's rain and curtains through unchanged", () => {
    const look = { curtain: 0.18, rain: 0.4 };
    expect(rendererConfig({ ...base, look }).look).toEqual(look);
    // Without an accent, the built-in look is Midnight's.
    expect(rendererConfig(base).look).toEqual(DEFAULT_LOOK);
  });

  it("keeps reduced motion static whatever the frame-rate choice", () => {
    expect(rendererConfig({ ...base, maxFps: 240, reducedMotion: true }).targetFps).toBe(1);
  });

  it("passes the light theme through", () => {
    expect(rendererConfig({ ...base, light: true }).light).toBe(true);
  });
});
