/**
 * Types shared by the graphics controller (main thread), the engine, and the worker.
 *
 * Kept free of DOM-only types so it compiles under both the DOM and WebWorker libraries.
 */

/** What the assistant is *actually* doing, derived only from real agent events. */
export type AgentVisualState =
  "idle" | "thinking" | "streaming" | "tool" | "awaiting-approval" | "completed" | "error";

/**
 * What kind of tool the assistant is running, when that changes how the background should look.
 * Like the visual state, it is set only from real tool-call events.
 *   web      searching or reading the web (sonar rings)
 *   scan     reading files, folders or the knowledge base (a band of light sweeps down)
 *   compute  running a command or an analysis (dots stream up in columns)
 *   image    creating or editing an image (dots swell and cycle colour)
 */
export type VisualActivity = "none" | "web" | "scan" | "compute" | "image";
/** The shader's effect ids; "none" draws no effect. */
export const ACTIVITY_INDEX: Record<VisualActivity, number> = {
  none: 0,
  web: 1,
  scan: 2,
  compute: 3,
  image: 4,
};

/**
 * The look an accent gives the animated background: how strongly it draws the aurora curtains
 * (`--bg-curtain`) and how much of the glyph rain it keeps (`--bg-rain`), both 0..1.
 */
export interface BackgroundLook {
  curtain: number;
  rain: number;
}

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
}

/** [x0, y0, x1, y1] in device pixels of the full window. */
export type CalmRect = readonly [number, number, number, number];

export interface PointerState {
  /** 0..1 across the window, 0 at the top left. */
  x: number;
  y: number;
  /** False once the pointer leaves the window or goes quiet. */
  active: boolean;
}

export interface RendererConfig {
  /** The accent's three background colours (`--aurora-1/2/3`). */
  palette: Palette;
  /** How strongly the curtains are drawn for the current accent, and how much rain it keeps. */
  look: BackgroundLook;
  /** 0..1, how strong the effect is. */
  intensity: number;
  /**
   * 0..1, how far the rain settles while the window is idle and the assistant is not working: a
   * left-alone window calms instead of humming, and the next input brings it back.
   */
  settle: number;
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
      /** The glyph-rain layer between the aurora and the content. */
      glyphCanvas?: OffscreenCanvas;
      width: number;
      height: number;
      config: RendererConfig;
    }
  | { t: "resize"; width: number; height: number }
  | { t: "visual"; state: AgentVisualState }
  | { t: "activity"; activity: VisualActivity }
  | { t: "pointer"; pointer: PointerState }
  | { t: "regions"; regions: FxRegion[]; dpr: number }
  /** The reading column the rain calms behind, in device pixels of the window; null for none. */
  | { t: "calm"; rect: CalmRect | null }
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
