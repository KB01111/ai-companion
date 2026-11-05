import { describe, expect, it } from "vitest";

import { PROFILES, rendererConfig } from "./profile";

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
      resolutionScale: 0.8,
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
    ["ultra", 240, 1],
    ["high", 120, 0.8],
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

  it("passes the light theme through", () => {
    expect(rendererConfig({ ...base, light: true }).light).toBe(true);
  });
});
