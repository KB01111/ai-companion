import type { AgentVisualState } from "@/graphics/protocol";

/**
 * What the Helios mark is doing. It mirrors the agent's visual state so the mark in the titlebar,
 * welcome screen and boot screen reflects what the assistant is really doing. "intro" is the
 * draw-on at mount, "static" is a still mark (no motion at all).
 */
export type LogoState = AgentVisualState | "intro" | "static";

/** Length of the draw-on intro; keep in step with the `intro` timings in styles/index.css. */
export const LOGO_INTRO_MS = 1100;

/**
 * Pick the mark's state. An explicit `animation` wins over the agent state; `"none"` always gives
 * a still mark, and so does reduced motion (the global CSS rule stops animations too, but a
 * still mark also skips the intro timer and gives tests and assistive tooling a stable state).
 */
export function resolveLogoState({
  animation,
  visual,
  intro,
  reducedMotion,
}: {
  animation?: AgentVisualState | "none" | undefined;
  visual: AgentVisualState;
  intro: boolean;
  reducedMotion: boolean;
}): LogoState {
  if (reducedMotion || animation === "none") return "static";
  if (intro) return "intro";
  return animation ?? visual;
}
