/**
 * Types shared by the graphics controller (main thread), the engine, and the worker.
 *
 * Kept free of DOM-only types so it compiles under both the DOM and WebWorker libraries.
 */

/** What the assistant is *actually* doing, derived only from real agent events. */
export type AgentVisualState =
  "idle" | "thinking" | "streaming" | "tool" | "awaiting-approval" | "completed" | "error";

export type GraphicsProfileName = "ultra" | "high" | "balanced" | "eco";

/** Theme colours as display-encoded sRGB, resolved on the page (a worker cannot read CSS). */
type Rgb = readonly [number, number, number];
export type Palette = readonly [Rgb, Rgb, Rgb];

/** The overlay effects an element can ask for; the numbers are the shader's `kind` values. */
export type FxKind = "rim" | "halo" | "orb";
export const FX_KIND_INDEX: Record<FxKind, number> = { rim: 0, halo: 1, orb: 2 };
/** The overlay shader's fixed region capacity. */
export const MAX_FX_REGIONS = 8;

/** One element the overlay draws around or into. Rects are in device pixels of the full window. */
export interface FxRegion {
  id: number;
  kind: FxKind;
  x: number;
  y: number;
  width: number;
  height: number;
  /** Corner radius in device pixels. */
  radius: number;
  /** 0..1 target strength, eased by the engine. */
  level: number;
  /** Visible ancestor scrollport, in full-window device pixels. */
  clip?: { x: number; y: number; width: number; height: number };
}

export interface PointerState {
  /** 0..1 across the window, 0 at the top left. */
  x: number;
  y: number;
  /** False once the pointer leaves the window or goes quiet. */
  active: boolean;
}

export interface RendererConfig {
  /** Teal / indigo / orchid ramp (`--aurora-1/2/3`). */
  palette: Palette;
  /** 0..1, how strong the effect is. */
  intensity: number;
  /** Frame-rate cap in frames per second. */
  targetFps: number;
  /** Fraction of the CSS size the canvas is rendered at; the background is smooth, so < 1 is free quality. */
  resolutionScale: number;
  /** Render a single static frame instead of animating. */
  reducedMotion: boolean;
  /** Light theme uses a softer, deeper blend. */
  light: boolean;
}

export interface Metrics {
  /** Frames submitted per second; does not measure presentation or GPU execution time. */
  fps: number;
  /** Automatic quality step in effect: 0 = full quality, higher = cheaper rendering. */
  quality: number;
  /** Average CPU time spent encoding and submitting one frame. GPU time is not measured. */
  frameMs: number;
}

export type ToWorker =
  | {
      t: "init";
      canvas: OffscreenCanvas;
      /** The interface-effects overlay; absent when that setting is off. */
      fxCanvas?: OffscreenCanvas;
      width: number;
      height: number;
      config: RendererConfig;
    }
  | { t: "resize"; width: number; height: number }
  | { t: "visual"; state: AgentVisualState }
  | { t: "pointer"; pointer: PointerState }
  | { t: "regions"; regions: FxRegion[]; dpr: number }
  | { t: "config"; config: RendererConfig }
  | { t: "suspend" }
  | { t: "resume" }
  | { t: "destroy" };

export type FromWorker =
  | { t: "ready"; adapter: string }
  | { t: "failed"; message: string }
  | { t: "metrics"; metrics: Metrics };

/**
 * A canvas the engine can draw to: an element on the main thread or an OffscreenCanvas in a worker.
 * Declared structurally because `HTMLCanvasElement` does not exist under the WebWorker lib.
 */
export interface CanvasLike {
  width: number;
  height: number;
  getContext(contextId: "webgpu"): GPUCanvasContext | null;
}
