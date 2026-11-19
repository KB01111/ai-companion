import { useEffect, useLayoutEffect, useMemo, useRef } from "react";

import { useSettings } from "@/features/settings/settings-store";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { cn } from "@/lib/utils";

import { useAgentActivity, useAgentVisual } from "./agent-state";
import { GraphicsController } from "./controller";
import { useForcedColors, useIdle, usePrefersReducedMotion, useResolvedTheme } from "./hooks";
import { useAuroraPalette, useBackgroundLook } from "./palette";
import { PerfOverlay } from "./PerfOverlay";
import { rendererConfig } from "./performance/profile";
import type { VisualActivity } from "./protocol";
import { graphicsStatusStore, useGraphicsMode, type GraphicsStatus } from "./status";

/** No input for this long (while the agent is idle) drops the background to a low frame rate. */
const IDLE_AFTER_MS = 30_000;

const patchStatus = (patch: Partial<GraphicsStatus>) =>
  graphicsStatusStore.update((s) => ({ ...s, ...patch }));

/**
 * Falling light streaks for the CSS backdrop: position across the window (%), width (px), fall time
 * and start offset (s). Fixed rather than random so the layout is the same on every start.
 */
const CSS_DOTS: readonly (readonly [x: number, size: number, rise: number, delay: number])[] = [
  [6, 3, 26, 0],
  [14, 5, 38, 9],
  [22, 2, 21, 4],
  [31, 4, 30, 15],
  [38, 6, 46, 2],
  [47, 3, 24, 18],
  [55, 4, 33, 7],
  [63, 2, 22, 12],
  [70, 5, 42, 20],
  [78, 3, 28, 3],
  [85, 4, 36, 11],
  [92, 2, 20, 6],
  [27, 3, 27, 22],
  [66, 4, 31, 26],
  [10, 2, 34, 17],
  [43, 2, 29, 24],
  [59, 3, 40, 14],
  [88, 2, 25, 19],
];

/**
 * A lightweight, GPU-free background. Shown when WebGPU is unavailable or has failed, and as the
 * quiet static backdrop when effects are switched off, so the window looks finished either way.
 */
function CssBackdrop({
  animated,
  activity = "none",
}: {
  animated: boolean;
  activity?: VisualActivity;
}) {
  return (
    <div
      aria-hidden
      data-animated={animated || undefined}
      data-activity={activity}
      className="css-backdrop absolute inset-0 overflow-hidden"
    >
      <div
        className={cn(
          "absolute -top-1/3 -left-1/4 h-[90%] w-[85%] rounded-full blur-3xl",
          animated && "animate-[drift_26s_ease-in-out_infinite_alternate]",
        )}
        style={{
          background:
            "radial-gradient(closest-side, color-mix(in oklch, var(--aurora-1) 40%, transparent), transparent)",
        }}
      />
      <div
        className={cn(
          "absolute -top-1/4 -right-1/4 h-[80%] w-[80%] rounded-full blur-3xl",
          animated && "animate-[drift_32s_ease-in-out_infinite_alternate-reverse]",
        )}
        style={{
          background:
            "radial-gradient(closest-side, color-mix(in oklch, var(--aurora-2) 38%, transparent), transparent)",
        }}
      />
      {CSS_DOTS.map(([x, size, rise, delay]) => (
        <span
          key={`${x}-${size}`}
          className="css-dot"
          style={
            {
              "--x": `${x}%`,
              "--size": `${size}px`,
              "--rise": `${rise}s`,
              "--delay": `-${delay}s`,
              "--lift": `-${Math.round((delay / 26) * 95)}vh`,
              // Like the GPU rain's calm zone: streaks through the middle, where text sits, stay
              // a whisper; the edges carry the movement.
              "--streak-strength": Math.abs(x - 50) > 28 ? 1 : 0.3,
            } as React.CSSProperties
          }
        />
      ))}
      <span className="css-sonar" />
    </div>
  );
}

/**
 * The animated aurora behind the window.
 *
 * React only decides *whether* to render and passes small semantic updates (agent state, profile,
 * visibility) to a GraphicsController; the render loop runs outside React, on a worker thread when
 * the platform allows it. When the window is hidden the loop is stopped, not throttled.
 */
export function AuroraBackground() {
  const containerRef = useRef<HTMLDivElement>(null);
  const fxContainerRef = useRef<HTMLDivElement>(null);
  const controllerRef = useRef<GraphicsController | null>(null);

  const settings = useSettings();
  const visible = useWindowVisible();
  const visual = useAgentVisual();
  const activity = useAgentActivity();
  // The glyph rain is the falling layer, so the aurora keeps its curtains but draws no bubbles.
  const accentLook = useBackgroundLook();
  const look = useMemo(() => ({ ...accentLook, bubbles: 0 }), [accentLook]);
  const mode = useGraphicsMode();
  const reducedMotion = usePrefersReducedMotion();
  const forcedColors = useForcedColors();
  const theme = useResolvedTheme(settings.theme);
  const palette = useAuroraPalette();
  const inactive = useIdle(IDLE_AFTER_MS);
  // Agent activity (streaming, tools, approvals) keeps the full rate even without user input.
  const idle = inactive && visual === "idle";

  const config = useMemo(
    () =>
      rendererConfig({
        profile: settings.graphicsProfile,
        maxFps: settings.maxFps,
        idle,
        intensity: settings.auroraIntensity,
        reducedMotion,
        light: theme === "light",
        palette,
        look,
      }),
    [
      settings.graphicsProfile,
      settings.maxFps,
      settings.auroraIntensity,
      idle,
      reducedMotion,
      theme,
      palette,
      look,
    ],
  );

  // Latest values for the (re)start effect without making it depend on them.
  const latest = useRef({ config, visual, activity, visible });
  // Written before the start effect below runs (layout effects precede passive ones).
  useLayoutEffect(() => {
    latest.current = { config, visual, activity, visible };
  });

  useEffect(() => {
    const container = containerRef.current;
    if (!settings.graphicsEnabled || forcedColors || !container) {
      patchStatus({ mode: "off", fps: 0, frameMs: 0, quality: 0, failure: undefined });
      return;
    }
    const { config: initial, visual: state, activity: kind, visible: shown } = latest.current;
    const fxContainer = settings.uiEffects ? fxContainerRef.current : null;
    const controller = new GraphicsController(container, initial, patchStatus, fxContainer);
    controllerRef.current = controller;
    controller.setVisual(state);
    controller.setActivity(kind);
    controller.setSuspended(!shown);
    void controller.start();
    return () => {
      controller.destroy();
      if (controllerRef.current === controller) controllerRef.current = null;
    };
  }, [settings.graphicsEnabled, settings.uiEffects, forcedColors]);

  useEffect(() => {
    controllerRef.current?.setConfig(config);
    patchStatus({ effectiveProfile: config.appliedProfile, targetFps: config.targetFps });
  }, [config]);
  useEffect(() => controllerRef.current?.setVisual(visual), [visual]);
  useEffect(() => controllerRef.current?.setActivity(activity), [activity]);
  useEffect(() => controllerRef.current?.setSuspended(!visible), [visible]);

  const gpuActive = mode === "webgpu-worker" || mode === "webgpu-main";
  return (
    <>
      <div
        ref={containerRef}
        aria-hidden
        className="pointer-events-none absolute inset-0 z-0 overflow-hidden"
      >
        {!forcedColors && !gpuActive && mode !== "off" && (
          <CssBackdrop animated={!reducedMotion && visible} activity={activity} />
        )}
        {!forcedColors && !settings.graphicsEnabled && <CssBackdrop animated={false} />}
        <PerfOverlay />
      </div>
      {/* Above the content, never in the way: element effects (rims, halos, orbs) are drawn here. */}
      <div
        ref={fxContainerRef}
        aria-hidden
        data-fx-overlay
        className="pointer-events-none absolute inset-0 z-20 overflow-hidden"
      />
    </>
  );
}
