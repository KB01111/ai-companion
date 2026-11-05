/**
 * Types shared by the graphics controller (main thread), the engine, and the worker.
 *
 * Kept free of DOM-only types so it compiles under both the DOM and WebWorker libraries.
 */

/** What the assistant is *actually* doing, derived only from real agent events. */
export type AgentVisualState =
  "idle" | "thinking" | "streaming" | "tool" | "awaiting-approval" | "completed" | "error";

export type GraphicsProfileName = "ultra" | "high" | "balanced" | "eco";

export interface RendererConfig {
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
  | { t: "init"; canvas: OffscreenCanvas; width: number; height: number; config: RendererConfig }
  | { t: "resize"; width: number; height: number }
  | { t: "visual"; state: AgentVisualState }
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
