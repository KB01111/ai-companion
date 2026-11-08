import { useEffect, useLayoutEffect, useMemo, useRef } from "react";

import { useSettings } from "@/features/settings/settings-store";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { cn } from "@/lib/utils";

import { useAgentVisual } from "./agent-state";
import { GraphicsController } from "./controller";
import { useForcedColors, useIdle, usePrefersReducedMotion, useResolvedTheme } from "./hooks";
import { useAuroraPalette } from "./palette";
import { PerfOverlay } from "./PerfOverlay";
import { rendererConfig } from "./performance/profile";
import { graphicsStatusStore, useGraphicsStatus, type GraphicsStatus } from "./status";

/** No input for this long (while the agent is idle) drops the background to a low frame rate. */
const IDLE_AFTER_MS = 30_000;

const patchStatus = (patch: Partial<GraphicsStatus>) =>
  graphicsStatusStore.update((s) => ({ ...s, ...patch }));

/**
 * A lightweight, GPU-free background. Shown when WebGPU is unavailable or has failed, and as the
 * quiet static backdrop when effects are switched off, so the window looks finished either way.
 */
function CssBackdrop({ animated }: { animated: boolean }) {
  return (
    <div aria-hidden className="absolute inset-0 overflow-hidden opacity-70">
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
  const status = useGraphicsStatus();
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
      }),
    [
      settings.graphicsProfile,
      settings.maxFps,
      settings.auroraIntensity,
      idle,
      reducedMotion,
      theme,
      palette,
    ],
  );

  // Latest values for the (re)start effect without making it depend on them.
  const latest = useRef({ config, visual, visible });
  // Written before the start effect below runs (layout effects precede passive ones).
  useLayoutEffect(() => {
    latest.current = { config, visual, visible };
  });

  useEffect(() => {
    const container = containerRef.current;
    if (!settings.graphicsEnabled || forcedColors || !container) {
      patchStatus({ mode: "off", fps: 0, frameMs: 0, quality: 0, failure: undefined });
      return;
    }
    const { config: initial, visual: state, visible: shown } = latest.current;
    const fxContainer = settings.uiEffects ? fxContainerRef.current : null;
    const controller = new GraphicsController(container, initial, patchStatus, fxContainer);
    controllerRef.current = controller;
    controller.setVisual(state);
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
  useEffect(() => controllerRef.current?.setSuspended(!visible), [visible]);

  const gpuActive = status.mode === "webgpu-worker" || status.mode === "webgpu-main";
  return (
    <>
      <div
        ref={containerRef}
        aria-hidden
        className="pointer-events-none absolute inset-0 z-0 overflow-hidden"
      >
        {!forcedColors && !gpuActive && status.mode !== "off" && (
          <CssBackdrop animated={!reducedMotion && visible} />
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
