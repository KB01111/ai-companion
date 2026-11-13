import { Store, useStore, useStoreSelector } from "@/lib/store";

/**
 * - `webgpu-worker`: rendering on an OffscreenCanvas in a Web Worker (the UI thread stays free).
 * - `webgpu-main`: WebGPU on the main thread (no OffscreenCanvas/worker support).
 * - `css-fallback`: WebGPU unavailable or failed; a lightweight CSS gradient is shown instead.
 * - `off`: effects disabled by the user, reduced-motion, or the window is hidden.
 */
type RendererMode = "webgpu-worker" | "webgpu-main" | "css-fallback" | "off";

export interface GraphicsStatus {
  mode: RendererMode;
  webgpuAvailable: boolean;
  /** Why WebGPU is not in use, when it is not. */
  failure?: string | undefined;
  adapter?: string | undefined;
  /** The selected background quality profile. Reduced motion can lower its frame target. */
  effectiveProfile: string;
  targetFps: number;
  /** Measured on the CPU side (frame-to-frame time), not GPU time. */
  fps: number;
  frameMs: number;
  /** Automatic quality step: 0 = full quality, higher = resolution/detail reduced to hold pacing. */
  quality: number;
  suspended: boolean;
}

export const initialGraphicsStatus: GraphicsStatus = {
  mode: "off",
  webgpuAvailable: false,
  effectiveProfile: "balanced",
  targetFps: 60,
  fps: 0,
  frameMs: 0,
  quality: 0,
  suspended: false,
};

export const graphicsStatusStore = new Store<GraphicsStatus>(initialGraphicsStatus);

/** The whole status, including the frame counters the worker reports about twice a second. */
export function useGraphicsStatus(): GraphicsStatus {
  return useStore(graphicsStatusStore);
}

/**
 * Just the renderer mode. Components that only care which path is drawing must use this: the
 * full status changes with every frame-rate report, and subscribing to it re-rendered the
 * composer and every tool card twice a second while nothing was happening.
 */
export function useGraphicsMode(): RendererMode {
  return useStoreSelector(graphicsStatusStore, (status) => status.mode);
}
