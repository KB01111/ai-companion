import type { GraphicsProfileName, RendererConfig } from "../protocol";

/** Frame-rate target and render scale per profile. Targets, not guarantees. */
export const PROFILES: Record<GraphicsProfileName, { fps: number; scale: number }> = {
  ultra: { fps: 240, scale: 1 },
  high: { fps: 120, scale: 0.8 },
  balanced: { fps: 60, scale: 0.55 },
  eco: { fps: 30, scale: 0.4 },
};

const ORDER: readonly GraphicsProfileName[] = ["eco", "balanced", "high", "ultra"];

export interface PowerContext {
  /** True when running on battery (not charging). */
  onBattery: boolean;
  /** 0..1, or null when the Battery Status API is unavailable. */
  batteryLevel: number | null;
}

export const MAINS: PowerContext = { onBattery: false, batteryLevel: null };

/**
 * The profile actually applied. The user's choice is a ceiling: on battery it is lowered so the
 * ambient animation never drains the laptop, and a low battery drops to Eco.
 */
export function effectiveProfile(
  requested: GraphicsProfileName,
  power: PowerContext,
): GraphicsProfileName {
  if (!power.onBattery) return requested;
  if (power.batteryLevel !== null && power.batteryLevel < 0.2) return "eco";
  const cap = ORDER.indexOf("balanced");
  return ORDER[Math.min(ORDER.indexOf(requested), cap)] ?? "balanced";
}

export function rendererConfig(args: {
  profile: GraphicsProfileName;
  power: PowerContext;
  intensity: number;
  reducedMotion: boolean;
  light: boolean;
}): RendererConfig & { appliedProfile: GraphicsProfileName } {
  const appliedProfile = effectiveProfile(args.profile, args.power);
  const { fps, scale } = PROFILES[appliedProfile];
  return {
    appliedProfile,
    intensity: Math.min(1, Math.max(0, args.intensity)),
    targetFps: args.reducedMotion ? 1 : fps,
    resolutionScale: scale,
    reducedMotion: args.reducedMotion,
    light: args.light,
  };
}
