import type { GraphicsProfileName, RendererConfig } from "../protocol";

/** Frame-rate target and render scale per profile. Targets, not guarantees. */
export const PROFILES: Record<GraphicsProfileName, { fps: number; scale: number }> = {
  ultra: { fps: 240, scale: 1 },
  high: { fps: 120, scale: 0.8 },
  balanced: { fps: 60, scale: 0.55 },
  eco: { fps: 30, scale: 0.4 },
};

export function rendererConfig(args: {
  profile: GraphicsProfileName;
  intensity: number;
  reducedMotion: boolean;
  light: boolean;
}): RendererConfig & { appliedProfile: GraphicsProfileName } {
  const appliedProfile = args.profile;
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
