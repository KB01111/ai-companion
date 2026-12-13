import { DEFAULT_PALETTE } from "../../lib/color";
import type { BackgroundLook, GraphicsProfileName, Palette, RendererConfig } from "../protocol";

/** Midnight's look, used when the caller does not pass the accent's own. */
export const DEFAULT_LOOK: BackgroundLook = { curtain: 0.42, rain: 1 };

/**
 * How far the rain settles in a window nobody is touching and the assistant is not working in. It
 * is a fraction, not a stop: the artwork stays, it just stops moving at full strength.
 */
export const IDLE_SETTLE = 0.75;

/**
 * Frame-rate target and render scale per profile. Targets, not guarantees. The scale applies to
 * the aurora canvas only: its curtains are soft gradients and its thinnest lines (the sonar rings)
 * are dozens of pixels wide, so it upscales invisibly from well below full size. The glyph rain has
 * its own full-resolution canvas. Auto-tuning lowers the scale further when the frame rate cannot
 * be held.
 */
export const PROFILES: Record<GraphicsProfileName, { fps: number; scale: number }> = {
  ultra: { fps: 240, scale: 0.75 },
  high: { fps: 120, scale: 0.65 },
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
  /** The accent's background look; Midnight's when omitted. */
  look?: BackgroundLook;
}): RendererConfig & { appliedProfile: GraphicsProfileName } {
  const appliedProfile = args.profile;
  const { fps, scale } = PROFILES[appliedProfile];
  return {
    appliedProfile,
    palette: args.palette ?? DEFAULT_PALETTE,
    look: args.look ?? DEFAULT_LOOK,
    intensity: Math.min(1, Math.max(0, args.intensity)),
    // A still picture never settles: reduced motion shows one frame at full strength.
    settle: args.idle && !args.reducedMotion ? IDLE_SETTLE : 1,
    targetFps: args.reducedMotion ? 1 : effectiveFps(fps, args.maxFps ?? 0, args.idle ?? false),
    resolutionScale: scale,
    reducedMotion: args.reducedMotion,
    light: args.light,
  };
}
