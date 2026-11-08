import { DEFAULT_PALETTE } from "../../lib/color";
import type { GraphicsProfileName, Palette, RendererConfig } from "../protocol";

/** Frame-rate target and render scale per profile. Targets, not guarantees. */
export const PROFILES: Record<GraphicsProfileName, { fps: number; scale: number }> = {
  ultra: { fps: 240, scale: 1 },
  high: { fps: 120, scale: 0.8 },
  balanced: { fps: 60, scale: 0.55 },
  eco: { fps: 30, scale: 0.4 },
};

/** Frame rate while the user is away: the background is ambient, so it need not run flat out. */
export const IDLE_FPS = 15;
/** Largest value the settings accept; the UI offers it as "Unlimited" (every display refresh). */
export const UNLIMITED_FPS = 1000;

/**
 * The frame cap to apply. An explicit user choice (`maxFps` > 0) wins over the quality profile's
 * own cap; 0 ("Auto") follows the profile. Idle time only ever lowers it.
 */
export function effectiveFps(profileFps: number, maxFps: number, idle: boolean): number {
  const chosen = maxFps > 0 ? maxFps : profileFps;
  return idle ? Math.min(chosen, IDLE_FPS) : chosen;
}

export function rendererConfig(args: {
  profile: GraphicsProfileName;
  /** 0 = auto (use the profile's cap). */
  maxFps?: number;
  /** No recent input and the agent is idle. */
  idle?: boolean;
  intensity: number;
  reducedMotion: boolean;
  light: boolean;
  /** Theme colours; the built-in aurora ramp when omitted. */
  palette?: Palette;
}): RendererConfig & { appliedProfile: GraphicsProfileName } {
  const appliedProfile = args.profile;
  const { fps, scale } = PROFILES[appliedProfile];
  return {
    appliedProfile,
    palette: args.palette ?? DEFAULT_PALETTE,
    intensity: Math.min(1, Math.max(0, args.intensity)),
    targetFps: args.reducedMotion ? 1 : effectiveFps(fps, args.maxFps ?? 0, args.idle ?? false),
    resolutionScale: scale,
    reducedMotion: args.reducedMotion,
    light: args.light,
  };
}
