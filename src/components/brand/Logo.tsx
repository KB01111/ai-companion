import { useEffect, useId, useState } from "react";

import { useAgentVisual } from "@/graphics/agent-state";
import type { AgentVisualState } from "@/graphics/protocol";
import { cn } from "@/lib/utils";

import { LOGO_INTRO_MS, resolveLogoState } from "./logo-state";
import {
  BRAND,
  CENTER,
  GRADIENT,
  GRID,
  MARK,
  arcPath,
  sparkCenter,
  sparkPath,
  type MarkVariant,
} from "./mark-geometry.mjs";

// The aurora tokens recolour the mark with the theme; the hex fallbacks are the same brand colours
// the raster icons use, so the mark is correct even where the tokens are not defined.
const STOP_COLORS = [
  "var(--aurora-1, " + BRAND.teal + ")",
  "var(--aurora-2, " + BRAND.indigo + ")",
  "var(--aurora-3, " + BRAND.orchid + ")",
];

const prefersReducedMotion = () =>
  typeof window.matchMedia === "function" &&
  window.matchMedia("(prefers-reduced-motion: reduce)")?.matches === true;

export interface LogoProps {
  className?: string;
  /** Force a mode. By default the mark follows the agent's visual state; "none" is a still mark. */
  animation?: AgentVisualState | "none";
  /** Draw the mark on when it mounts (arcs first, then the core). */
  intro?: boolean;
  /** Spin the orbit up on hover. Needs a pointer-reachable (not window-drag) host. */
  interactive?: boolean;
  /** The small variant is a heavier ring and the sun, without the spark, for 32px and below. */
  variant?: MarkVariant;
}

/**
 * The Helios mark: a sun, an orbit ring and a companion spark in the ring's gap. The geometry and brand colours come
 * from mark-geometry.mjs (shared with the raster icons); the motion is CSS keyframes in
 * styles/index.css, selected by `data-logo-state`, so it stops with reduced motion, forced colours
 * and a hidden window like every other animation.
 *
 * Each part is its own stacked layer: a plain <span> holding one <svg>, and the keyframes only
 * move or fade those spans. A transform animation on an SVG element (the outer <svg> included)
 * makes the browser restyle, and inside an SVG also lay out, the page on every frame; on an HTML
 * box it is handed to the compositor and costs nothing on the main thread. The mark animates all the time (it breathes while idle), so that matters.
 */
export function Logo({
  className,
  animation,
  intro = false,
  interactive = false,
  variant = "full",
}: LogoProps) {
  const id = useId();
  const visual = useAgentVisual();
  const [reducedMotion] = useState(prefersReducedMotion);
  const [introDone, setIntroDone] = useState(false);
  const introPlaying = intro && !introDone && !reducedMotion;
  useEffect(() => {
    if (!introPlaying) return;
    const timer = window.setTimeout(() => setIntroDone(true), LOGO_INTRO_MS);
    return () => window.clearTimeout(timer);
  }, [introPlaying]);

  const state = resolveLogoState({ animation, visual, intro: introPlaying, reducedMotion });
  const shape = MARK[variant];
  const gradient = `${id}-g`;
  const hot = `${id}-h`;
  const halo = `${id}-a`;
  const spark = shape.spark;
  const viewBox = `0 0 ${GRID} ${GRID}`;
  const sparkAt = spark ? sparkCenter(spark) : null;
  return (
    <span
      aria-hidden
      className={cn("helios-logo size-6", className)}
      data-logo-state={state}
      data-logo-variant={variant}
      data-logo-interactive={interactive ? "" : undefined}
    >
      <svg width="0" height="0" className="absolute" focusable="false">
        <defs>
          <linearGradient
            id={gradient}
            x1={GRADIENT.x1}
            y1={GRADIENT.y1}
            x2={GRADIENT.x2}
            y2={GRADIENT.y2}
            gradientUnits="userSpaceOnUse"
          >
            {GRADIENT.stops.map(([offset], i) => (
              <stop key={offset} offset={offset} style={{ stopColor: STOP_COLORS[i] }} />
            ))}
          </linearGradient>
          <radialGradient id={hot}>
            <stop offset="0" stopColor={BRAND.hot} stopOpacity={shape.core.hot} />
            <stop offset="1" stopColor={BRAND.hot} stopOpacity="0" />
          </radialGradient>
          <radialGradient id={halo}>
            <stop offset="0.5" style={{ stopColor: "var(--logo-halo)" }} stopOpacity="0" />
            <stop offset="0.78" style={{ stopColor: "var(--logo-halo)" }} stopOpacity="0.6" />
            <stop offset="1" style={{ stopColor: "var(--logo-halo)" }} stopOpacity="0" />
          </radialGradient>
        </defs>
      </svg>
      <span data-part="halo">
        <svg viewBox={viewBox} focusable="false">
          <circle cx={CENTER} cy={CENTER} r="34" fill={`url(#${halo})`} />
        </svg>
      </span>
      {shape.arcs.map((arc) => (
        <span key={arc.id} data-part={arc.id}>
          <svg viewBox={viewBox} fill="none" focusable="false">
            <path
              d={arcPath(arc)}
              pathLength={1}
              stroke={`url(#${gradient})`}
              strokeWidth={arc.width}
              strokeLinecap="round"
            />
          </svg>
        </span>
      ))}
      {spark && sparkAt ? (
        <span data-part="spark">
          <span
            data-part="spark-star"
            // The spark scales about its own centre, not the middle of the mark.
            style={{
              transformOrigin: `${(sparkAt.x / GRID) * 100}% ${(sparkAt.y / GRID) * 100}%`,
            }}
          >
            <svg viewBox={viewBox} focusable="false">
              <path d={sparkPath(spark)} fill={`url(#${gradient})`} />
            </svg>
          </span>
        </span>
      ) : null}
      <span data-part="core">
        <svg viewBox={viewBox} focusable="false">
          <circle cx={CENTER} cy={CENTER} r={shape.core.r} fill={`url(#${gradient})`} />
          {shape.core.hot > 0 ? (
            <circle cx={CENTER} cy={CENTER} r={shape.core.r} fill={`url(#${hot})`} />
          ) : null}
        </svg>
      </span>
    </span>
  );
}

/**
 * The mark on a CSS tile (a card with a soft aurora wash). Unlike a bitmap of the app icon it is
 * crisp at every DPI and has a single rounded corner, so it replaces the scaled-down icon PNG.
 */
export function LogoTile({
  className,
  logoClassName,
  ...logo
}: LogoProps & { logoClassName?: string }) {
  const visual = useAgentVisual();
  const [reducedMotion] = useState(prefersReducedMotion);
  const tileState = resolveLogoState({
    animation: logo.animation,
    visual,
    intro: Boolean(logo.intro),
    reducedMotion,
  });
  return (
    <span
      aria-hidden
      data-logo-tile-state={tileState}
      className={cn(
        "logo-tile relative size-7 shrink-0 rounded-lg transition-[border-color,box-shadow] duration-200 ease-out",
        tileState === "thinking" && "border-primary/40 shadow-[0_0_10px_-3px_var(--ring)]",
        tileState === "streaming" && "border-primary/55 shadow-[0_0_12px_-2px_var(--primary)]",
        tileState === "tool" && "border-link/45 shadow-[0_0_10px_-3px_var(--link)]",
        tileState === "awaiting-approval" &&
          "border-warning/50 shadow-[0_0_10px_-3px_var(--warning)]",
        tileState === "error" && "border-destructive/55 shadow-[0_0_10px_-3px_var(--destructive)]",
        className,
      )}
    >
      <Logo className={cn("size-[78%]", logoClassName)} {...logo} />
    </span>
  );
}
