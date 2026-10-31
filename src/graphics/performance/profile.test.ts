import { describe, expect, it } from "vitest";

import { effectiveProfile, MAINS, PROFILES, rendererConfig } from "./profile";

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

  it("uses exactly what the user chose on mains power", () => {
    for (const p of ["eco", "balanced", "high", "ultra"] as const)
      expect(effectiveProfile(p, MAINS)).toBe(p);
  });

  it("caps the profile at Balanced on battery, and never raises a lower choice", () => {
    const battery = { onBattery: true, batteryLevel: 0.8 };
    expect(effectiveProfile("ultra", battery)).toBe("balanced");
    expect(effectiveProfile("high", battery)).toBe("balanced");
    expect(effectiveProfile("balanced", battery)).toBe("balanced");
    expect(effectiveProfile("eco", battery)).toBe("eco");
  });

  it("drops to Eco on a low battery", () => {
    expect(effectiveProfile("ultra", { onBattery: true, batteryLevel: 0.15 })).toBe("eco");
    expect(effectiveProfile("balanced", { onBattery: true, batteryLevel: 0.19 })).toBe("eco");
    expect(effectiveProfile("balanced", { onBattery: true, batteryLevel: 0.2 })).toBe("balanced");
  });

  it("ignores the battery level when the API reports none", () => {
    expect(effectiveProfile("ultra", { onBattery: true, batteryLevel: null })).toBe("balanced");
  });

  it("does not throttle when the battery API says it is charging", () => {
    expect(effectiveProfile("ultra", { onBattery: false, batteryLevel: 0.05 })).toBe("ultra");
  });
});

describe("rendererConfig", () => {
  const base = {
    profile: "high" as const,
    power: MAINS,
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

  it("reports the profile it actually applied, not the one requested", () => {
    const c = rendererConfig({
      ...base,
      profile: "ultra",
      power: { onBattery: true, batteryLevel: 0.9 },
    });
    expect(c.appliedProfile).toBe("balanced");
    expect(c.targetFps).toBe(60);
  });

  it("passes the light theme through", () => {
    expect(rendererConfig({ ...base, light: true }).light).toBe(true);
  });
});
