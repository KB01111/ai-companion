import type {
  AgentVisualState,
  CalmRect,
  CanvasLike,
  FxRegion,
  Metrics,
  PointerState,
  RendererConfig,
  VisualActivity,
} from "../protocol";
import { ACTIVITY_INDEX, MAX_FX_REGIONS } from "../protocol";

import { FrameLoop } from "./frame-loop";
import { FxRenderer, type FxDrawRegion } from "./fx-renderer";
import { GlyphRenderer } from "./glyph-renderer";
import { GpuContext } from "./gpu-context";
import { QualityTuner } from "./quality-tuner";
import { AuroraRenderer } from "./renderer";
import { approach, EffectSmoother, StateSmoother, type VisualParams } from "./state-params";

export interface EngineHost {
  metrics(metrics: Metrics): void;
  /** The GPU path cannot continue (device lost beyond recovery). The host should fall back. */
  failed(message: string): void;
}

const MAX_RECOVERIES = 3;
const REPORT_EVERY_MS = 500;
/**
 * Display ticks measured with the GPU idle before the first animated frame. Ten samples are
 * enough at any refresh rate and cost 40 ms at 240 Hz, 167 ms at 60 Hz.
 */
const PROBE_TICKS = 10;
/** How fast the pointer position follows the real pointer (per second). */
const POINTER_RATE = 9;
/** How fast the pointer's influence fades in and out (per second). */
const POINTER_FADE_RATE = 4;
/** How fast the rain settles into, or out of, an idle window (per second): slow enough to be calm. */
const SETTLE_RATE = 0.7;
/** Below this share of rain, the glyph pass is skipped entirely instead of drawing nothing visible. */
const RAIN_MIN_VISIBLE = 0.02;
/** How fast an overlay region fades to its target strength (per second). */
const REGION_RATE = 8;
/** The overlay drops to this fraction of full resolution once auto-tuning has stepped down twice. */
const FX_REDUCED_SCALE = 0.75;
/**
 * Ambient layers (glyph rain, interface effects) update at 60 Hz even when the aurora runs at 120
 * or 240. They are slow, soft overlays: a higher cadence is invisible, but it costs another
 * full-screen transparent pass (and another compositor update of a layer above the content) on
 * every display refresh.
 */
const AMBIENT_INTERVAL_S = 1 / 60;
/** The aurora's cadence at rest (see `auroraDue`). */
const AURORA_REST_INTERVAL_S = 1 / 30;

interface LiveRegion {
  region: FxRegion;
  /** Eased strength actually drawn. */
  level: number;
}

/**
 * Whether the render loop should be running: only with something to draw, while the owning
 * window is visible, before destroy, and while motion is allowed. Pure so the hidden-window
 * pause decision can be tested on its own.
 */
export function shouldRunLoop(state: {
  rendererReady: boolean;
  suspended: boolean;
  destroyed: boolean;
  reducedMotion: boolean;
}): boolean {
  return state.rendererReady && !state.suspended && !state.destroyed && !state.reducedMotion;
}

/**
 * The renderers, their animation loop and state smoothing. It runs identically on the main thread
 * and inside the worker; neither React nor the DOM is involved, so rendering cost never depends on
 * the UI re-rendering.
 *
 * Two passes share one GPU device: the aurora behind the content and, when the interface-effects
 * setting is on, a transparent overlay above it for rims, halos and orbs.
 */
export class GraphicsEngine {
  private gpu: GpuContext | null = null;
  private renderer: AuroraRenderer | null = null;
  private fx: FxRenderer | null = null;
  private glyphs: GlyphRenderer | null = null;
  private canvas: CanvasLike | null = null;
  private fxCanvas: CanvasLike | null = null;
  private glyphCanvas: CanvasLike | null = null;
  private config: RendererConfig | null = null;
  private size = { width: 1, height: 1 };
  private readonly smoother = new StateSmoother();
  private readonly effect = new EffectSmoother();
  private readonly tuner = new QualityTuner();
  private readonly loop: FrameLoop;
  private suspended = false;
  private destroyed = false;
  private recoveries = 0;

  private regions = new Map<number, LiveRegion>();
  /** Where the reading column is (device pixels), so the rain can calm behind it. */
  private calmRect: CalmRect | null = null;
  private dpr = 1;
  /** True while the overlay holds drawn regions, so one more frame can clear it. */
  private fxDirty = false;
  /** Seconds of animation, unaffected by the agent-state speed. */
  private time = 0;
  /** Seconds of glyph-rain animation: it speeds up with the agent state, so it is kept apart. */
  private glyphTime = 7.3;
  private pointerTarget: PointerState = { x: 0.5, y: 0.5, active: false };
  private pointer = { x: 0.5, y: 0.5, strength: 0 };
  /** Eased share of the rain an idle window keeps (see `RendererConfig.settle`). */
  private settle = 1;
  /** True while the rain canvas has been wiped because the accent turned the rain off. */
  private rainCleared = false;

  private frames = 0;
  private cpuMsTotal = 0;
  private lastReport = 0;
  private lastMetrics = { fps: 0, frameMs: 0 };
  /** When each layer last drew, on the animation clock. */
  private lastAuroraAt = Number.NEGATIVE_INFINITY;
  private lastGlyphAt = Number.NEGATIVE_INFINITY;
  private lastFxAt = Number.NEGATIVE_INFINITY;
  /** Seconds of glyph motion since the last time the (60 Hz) rain pass actually drew. */
  private glyphStepDt = 0;
  /** Measuring the display cadence with no GPU work in flight (see `startProbe`). */
  private probing = false;
  private probeTicks = 0;
  private probeSum = 0;

  constructor(private readonly host: EngineHost) {
    this.loop = new FrameLoop(
      (dt) => this.frame(dt, true),
      () => this.config?.targetFps ?? 60,
      (tickMs) => this.onTick(tickMs),
    );
  }

  /** Create the GPU objects and draw the first frame. Rejects if WebGPU cannot be used. */
  async init(
    canvas: CanvasLike,
    size: { width: number; height: number },
    config: RendererConfig,
    fxCanvas?: CanvasLike,
    glyphCanvas?: CanvasLike,
  ): Promise<{ adapter: string }> {
    this.canvas = canvas;
    this.fxCanvas = fxCanvas ?? null;
    this.glyphCanvas = glyphCanvas ?? null;
    this.config = config;
    this.size = size;
    this.applySize();
    await this.createGpu();
    this.frame(0.016, false);
    this.syncLoop();
    return { adapter: this.gpu?.adapterName ?? "unknown adapter" };
  }

  setVisual(state: AgentVisualState): void {
    this.smoother.setState(state);
    if (this.isStatic()) {
      // No animation loop: jump straight to the new look and draw it once.
      this.smoother.step(10, false);
      this.frame(0, false);
    }
  }

  /** The running tool's kind: selects a tool-specific background effect, eased in and out. */
  setActivity(activity: VisualActivity): void {
    this.effect.set(ACTIVITY_INDEX[activity]);
    if (this.isStatic()) {
      // Reduced motion keeps the picture still, so no effect is drawn at all.
      this.effect.set(0);
      this.effect.step(0, false);
      this.frame(0, false);
    }
  }

  /** Where the pointer is (0..1 across the window). The background leans toward it. */
  setPointer(pointer: PointerState): void {
    this.pointerTarget = pointer;
    // The first sample jumps in so the bloom does not sweep in from the middle of the window.
    if (pointer.active && this.pointer.strength < 0.01) {
      this.pointer.x = pointer.x;
      this.pointer.y = pointer.y;
    }
  }

  /** The reading column the rain settles behind, in device pixels of the window. */
  setCalm(rect: CalmRect | null): void {
    this.calmRect = rect;
    if (!this.loop.isRunning) this.frame(0, false);
  }

  /** The elements the overlay draws around, in device pixels; `dpr` converts CSS pixels. */
  setRegions(regions: readonly FxRegion[], dpr: number): void {
    this.dpr = Math.max(0.5, dpr);
    const next = new Map<number, LiveRegion>();
    for (const region of regions.slice(0, MAX_FX_REGIONS)) {
      next.set(region.id, { region, level: this.regions.get(region.id)?.level ?? 0 });
    }
    const hadRegions = this.regions.size > 0;
    this.regions = next;
    // A newly visible effect must appear at once, not wait for the ambient layer's next tick.
    // Re-measuring the same regions (typing, scrolling) does not bypass that cadence.
    if (!hadRegions && next.size > 0) this.lastFxAt = Number.NEGATIVE_INFINITY;
    if (!this.loop.isRunning) {
      // No animation loop (reduced motion or hidden): jump to the target and draw once.
      for (const live of this.regions.values()) live.level = live.region.level;
      this.frame(0, false);
    }
  }

  setConfig(config: RendererConfig): void {
    this.config = config;
    this.applySize();
    this.syncLoop();
    if (!this.loop.isRunning) this.frame(0, false);
  }

  /** `width`/`height` are device pixels of the full-size canvas box. */
  resize(width: number, height: number): void {
    this.size = { width, height };
    this.applySize();
    // A resize also covers the window moving to a monitor with another refresh rate or scale, so
    // measure the cadence afresh instead of comparing against the previous display's baseline.
    this.tuner.reset();
    if (!this.loop.isRunning) this.frame(0, false);
  }

  /** Stop all rendering work (window hidden, tab backgrounded). */
  suspend(): void {
    this.suspended = true;
    this.syncLoop();
  }

  resume(): void {
    this.suspended = false;
    this.syncLoop();
    if (!this.loop.isRunning) this.frame(0, false);
  }

  destroy(): void {
    this.destroyed = true;
    this.loop.stop();
    this.destroyGpu();
    this.canvas = null;
    this.fxCanvas = null;
    this.glyphCanvas = null;
    this.regions.clear();
  }

  private isStatic(): boolean {
    return this.config?.reducedMotion === true;
  }

  private syncLoop(): void {
    if (
      shouldRunLoop({
        rendererReady: this.renderer !== null,
        suspended: this.suspended,
        destroyed: this.destroyed,
        reducedMotion: this.isStatic(),
      })
    ) {
      if (!this.loop.isRunning) {
        // Measure the display before the shader can drag the cadence down. If the first loaded
        // window sets the baseline instead, a slow start looks like the display's own rate and
        // the tuner never steps quality down: this is how a 240 Hz laptop stayed at ~60 FPS.
        this.startProbe();
      }
      this.lastReport = performance.now();
      this.loop.start();
    } else {
      this.loop.stop();
    }
  }

  /** Skip rendering for a few display ticks so the measured cadence is the true refresh rate. */
  private startProbe(): void {
    this.probing = true;
    this.probeTicks = 0;
    this.probeSum = 0;
    this.tuner.reset();
  }

  private async createGpu(): Promise<void> {
    // `destroy()` clears the canvases while GPU setup is still awaiting, so use local copies and
    // stop quietly (resolve, not reject) if the engine went away in the meantime.
    const canvas = this.canvas;
    const fxCanvas = this.fxCanvas;
    const glyphCanvas = this.glyphCanvas;
    if (!canvas || this.destroyed) return;
    const gpu = await GpuContext.create();
    if (this.destroyed) {
      gpu.destroy();
      return;
    }
    try {
      const renderer = await AuroraRenderer.create(gpu, canvas);
      const fx = fxCanvas ? await FxRenderer.create(gpu, fxCanvas) : null;
      const glyphs = glyphCanvas ? await GlyphRenderer.create(gpu, glyphCanvas) : null;
      if (this.destroyed) {
        renderer.destroy();
        fx?.destroy();
        glyphs?.destroy();
        gpu.destroy();
        return;
      }
      this.gpu = gpu;
      this.renderer = renderer;
      this.fx = fx;
      this.glyphs = glyphs;
      this.fxDirty = false;
      this.watchForLoss(gpu);
    } catch (error) {
      gpu.destroy();
      throw error;
    }
  }

  private destroyGpu(): void {
    this.renderer?.destroy();
    this.fx?.destroy();
    this.glyphs?.destroy();
    this.gpu?.destroy();
    this.renderer = null;
    this.fx = null;
    this.glyphs = null;
    this.gpu = null;
  }

  private applySize(): void {
    if (!this.canvas || !this.config) return;
    // The profile's scale, further reduced when the tuner finds the frame rate cannot be sustained.
    const scale = Math.min(
      1,
      Math.max(0.1, this.config.resolutionScale * this.tuner.current.scale),
    );
    const width = Math.max(1, Math.round(this.size.width * scale));
    const height = Math.max(1, Math.round(this.size.height * scale));
    // Assigning an unchanged size would needlessly reallocate the swap chain.
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
      // Resizing clears the canvas, so the throttled aurora must redraw on the very next frame.
      this.lastAuroraAt = Number.NEGATIVE_INFINITY;
    }

    // Glyphs are small, high-contrast shapes: full resolution until the tuner steps down twice.
    if (this.glyphCanvas) {
      const glyphScale = this.tuner.level >= 2 ? FX_REDUCED_SCALE : 1;
      const glyphWidth = Math.max(1, Math.round(this.size.width * glyphScale));
      const glyphHeight = Math.max(1, Math.round(this.size.height * glyphScale));
      if (this.glyphCanvas.width !== glyphWidth) this.glyphCanvas.width = glyphWidth;
      if (this.glyphCanvas.height !== glyphHeight) this.glyphCanvas.height = glyphHeight;
    }

    // The overlay carries thin, crisp lines, so it stays at full resolution until the tuner has
    // had to step down twice.
    if (this.fxCanvas) {
      const fxScale = this.tuner.level >= 2 ? FX_REDUCED_SCALE : 1;
      const fxWidth = Math.max(1, Math.round(this.size.width * fxScale));
      const fxHeight = Math.max(1, Math.round(this.size.height * fxScale));
      if (this.fxCanvas.width !== fxWidth) this.fxCanvas.width = fxWidth;
      if (this.fxCanvas.height !== fxHeight) this.fxCanvas.height = fxHeight;
    }
  }

  private frame(dt: number, animate: boolean): void {
    const renderer = this.renderer;
    const config = this.config;
    const canvas = this.canvas;
    if (!renderer || !config || !canvas || this.destroyed || this.suspended) return;
    // Leave the GPU idle while the display cadence is being measured.
    if (animate && this.probing) return;

    const started = performance.now();
    const moving = animate && !config.reducedMotion;
    const p = this.smoother.step(dt, moving);
    if (moving) this.time += dt;
    // A still frame (reduced motion, a one-off redraw) shows no tool effect; an animated one eases.
    if (moving) this.effect.step(dt, true);
    else if (config.reducedMotion) {
      this.effect.set(0);
      this.effect.step(0, false);
    }
    this.stepPointer(dt, moving);
    this.stepSettle(config, dt, moving);
    // One command buffer for every pass. Three separate submits serialise the queue and let the
    // aurora, the glyphs and the overlay land in different frames.
    const encoder = this.gpu?.device.createCommandEncoder() ?? null;
    try {
      if (this.auroraDue(moving)) this.drawAurora(renderer, config, canvas, p, encoder);
      this.drawGlyphs(config, p, dt, moving, encoder ?? undefined);
      this.drawFx(config, p, dt, moving, encoder ?? undefined);
      if (encoder) this.gpu?.device.queue.submit([encoder.finish()]);
    } catch (error) {
      // A thrown draw means the device is gone or the canvas became invalid; recovery runs from the
      // device-lost promise, so just stop this frame.
      console.warn("aurora draw failed", error);
      return;
    }
    this.record(started, animate);
  }

  /**
   * The curtains drift over tens of seconds, so redrawing them on every display refresh (up to
   * 240 Hz) is invisible work: they are drawn at 30 Hz at rest and at 60 Hz while a tool effect or
   * the pointer moves something faster. The canvas keeps showing the last frame in between.
   * Still frames (reduced motion, one-off redraws) always draw.
   */
  private auroraDue(moving: boolean): boolean {
    if (!moving) return true;
    const lively = this.effect.amount > 0.001 || this.pointer.strength > 0.01;
    const interval = lively ? AMBIENT_INTERVAL_S : AURORA_REST_INTERVAL_S;
    // A little tolerance: summed frame times land a hair under the interval (8 x 1/240 s is not
    // exactly 1/30 s in floating point), which would otherwise skip one extra display frame.
    if (this.time - this.lastAuroraAt < interval - 1e-4) return false;
    this.lastAuroraAt = this.time;
    return true;
  }

  private drawAurora(
    renderer: AuroraRenderer,
    config: RendererConfig,
    canvas: CanvasLike,
    p: Readonly<VisualParams>,
    encoder: GPUCommandEncoder | null,
  ): void {
    renderer.draw(
      {
        width: canvas.width,
        height: canvas.height,
        phase: this.smoother.phase,
        intensity: config.intensity,
        flow: p.flow,
        pulse: p.pulse,
        tint: p.tint,
        tintAmount: p.tintAmount,
        light: config.light,
        octaves: this.tuner.current.octaves,
        palette: config.palette,
        pointer: this.pointer,
        time: this.time,
        effect: this.effect.id,
        effectAmount: this.effect.amount,
        look: config.look,
      },
      encoder ?? undefined,
    );
  }

  private stepPointer(dt: number, moving: boolean): void {
    if (!moving) {
      this.pointer.strength = 0;
      return;
    }
    const target = this.pointerTarget;
    this.pointer.x = approach(this.pointer.x, target.x, dt, POINTER_RATE);
    this.pointer.y = approach(this.pointer.y, target.y, dt, POINTER_RATE);
    this.pointer.strength = approach(
      this.pointer.strength,
      target.active ? 1 : 0,
      dt,
      POINTER_FADE_RATE,
    );
  }

  /**
   * Ease the rain into, or out of, a settled idle window. A still frame (reduced motion, a one-off
   * redraw) jumps straight to the wanted value, so the drawn picture never depends on history.
   */
  private stepSettle(config: RendererConfig, dt: number, moving: boolean): void {
    const wanted = Math.min(1, Math.max(0, config.settle));
    this.settle = moving ? approach(this.settle, wanted, dt, SETTLE_RATE) : wanted;
  }

  /**
   * The glyph rain: a current that bends and drifts in colour, falls faster while the assistant
   * works, takes the state's tint and the running tool's effect, parts around the pointer, and
   * calms behind the reading column.
   */
  private drawGlyphs(
    config: RendererConfig,
    p: Readonly<VisualParams>,
    dt: number,
    moving: boolean,
    encoder?: GPUCommandEncoder,
  ): void {
    const glyphs = this.glyphs;
    const canvas = this.glyphCanvas;
    if (!glyphs || !canvas) return;
    // The accent can turn the rain down to nothing: wipe it once, then leave the pass out.
    const rain = Math.min(1, Math.max(0, config.look.rain)) * this.settle;
    if (rain < RAIN_MIN_VISIBLE) {
      if (!this.rainCleared) {
        glyphs.clear(encoder);
        this.rainCleared = true;
      }
      return;
    }
    this.rainCleared = false;
    if (moving) {
      this.glyphTime += dt * p.rain;
      this.glyphStepDt += dt;
    }
    // Ambient: it falls slowly enough that 60 Hz is indistinguishable from the display rate, and
    // skipping the pass keeps a full-screen transparent layer off most display refreshes.
    if (moving && this.time - this.lastGlyphAt < AMBIENT_INTERVAL_S) return;
    this.lastGlyphAt = this.time;
    // Feed the wake the time it actually skipped, or the pointer's stir would settle more slowly
    // at 240 Hz than at 60 Hz.
    const stepDt = moving ? Math.min(this.glyphStepDt, 0.1) : 0;
    this.glyphStepDt = 0;
    const scale = canvas.width / Math.max(1, this.size.width);
    glyphs.stepWake(
      stepDt,
      this.pointer.x,
      this.pointer.strength,
      this.size.width / this.dpr,
      moving,
    );
    glyphs.draw(
      {
        width: canvas.width,
        height: canvas.height,
        time: this.glyphTime,
        unit: this.dpr * scale,
        palette: config.palette,
        // Ambient, not a feature: the rain stays a texture at the edges of the window.
        opacity: (config.light ? 0.24 : 0.28) + config.intensity * 0.28,
        rain,
        // The bend follows the state's flow, so a waiting or failed run holds nearly straight.
        sway: config.reducedMotion ? 0 : Math.min(1, p.flow * (0.45 + config.intensity * 0.6)),
        colourFlow: 0.4 + config.intensity * 0.5,
        tint: p.tint,
        tintAmount: Math.min(0.7, p.tintAmount * 1.6),
        effect: this.effect.id,
        effectAmount: this.effect.amount,
        pulse: p.pulse,
        calmRect: this.calmRect
          ? [
              this.calmRect[0] * scale,
              this.calmRect[1] * scale,
              this.calmRect[2] * scale,
              this.calmRect[3] * scale,
            ]
          : null,
        calm: config.light ? 0.9 : 0.86,
        light: config.light,
        layers: this.tuner.current.rainLayers,
      },
      encoder,
    );
  }

  private drawFx(
    config: RendererConfig,
    p: { tint: readonly [number, number, number]; tintAmount: number; pulse: number },
    dt: number,
    moving: boolean,
    encoder?: GPUCommandEncoder,
  ): void {
    const fx = this.fx;
    const canvas = this.fxCanvas;
    if (!fx || !canvas) return;
    // Nothing on screen and nothing left to clear: skip the pass entirely.
    if (this.regions.size === 0 && !this.fxDirty) return;

    // Ease every frame, so a region that becomes due mid-interval is drawn at the right strength.
    for (const live of this.regions.values()) {
      live.level = moving
        ? approach(live.level, live.region.level, dt, REGION_RATE)
        : live.region.level;
    }

    // Ambient cadence. The one exception is the frame that clears the canvas after the last
    // region disappears, which must not wait for the next tick.
    const clearing = this.regions.size === 0;
    if (moving && !clearing && this.time - this.lastFxAt < AMBIENT_INTERVAL_S) return;
    this.lastFxAt = this.time;

    const scale = canvas.width / Math.max(1, this.size.width);
    const regions: FxDrawRegion[] = [];
    for (const live of this.regions.values()) {
      const r = live.region;
      regions.push({
        kind: r.kind,
        x: r.x * scale,
        y: r.y * scale,
        width: r.width * scale,
        height: r.height * scale,
        radius: r.radius * scale,
        level: live.level,
        seed: (r.id * 0.6180339887) % 1,
      });
    }
    fx.draw(
      {
        width: canvas.width,
        height: canvas.height,
        time: this.time,
        intensity: Math.min(1, 0.45 + config.intensity * 0.9),
        light: config.light,
        unit: this.dpr * scale,
        tint: p.tint,
        tintAmount: p.tintAmount,
        pulse: p.pulse,
        palette: config.palette,
        regions,
      },
      encoder,
    );
    // After the last region goes away one more (empty) frame is needed to clear the overlay.
    this.fxDirty = regions.length > 0;
  }

  private record(started: number, animate: boolean): void {
    if (!animate) return;
    const now = performance.now();
    this.frames += 1;
    this.cpuMsTotal += now - started;
    const elapsed = now - this.lastReport;
    if (elapsed >= REPORT_EVERY_MS) {
      this.lastMetrics = {
        fps: (this.frames * 1000) / elapsed,
        frameMs: this.cpuMsTotal / this.frames,
      };
      this.host.metrics({ ...this.lastMetrics, quality: this.tuner.level });
      this.frames = 0;
      this.cpuMsTotal = 0;
      this.lastReport = now;
    }
  }

  /** Frame pacing feedback: lower resolution and shader detail when the display cadence slips. */
  private onTick(tickMs: number): void {
    if (this.probing) {
      if (Number.isFinite(tickMs) && tickMs > 1 && tickMs < 250) {
        this.probeTicks += 1;
        this.probeSum += tickMs;
      }
      if (this.probeTicks >= PROBE_TICKS) {
        this.probing = false;
        this.tuner.setDisplayInterval(this.probeSum / this.probeTicks);
        // The probe frames were not drawn; do not report them as a slow second.
        this.lastReport = performance.now();
      }
      return;
    }
    if (!this.tuner.record(tickMs)) return;
    this.applySize();
    this.host.metrics({ ...this.lastMetrics, quality: this.tuner.level });
  }

  private watchForLoss(gpu: GpuContext): void {
    void gpu.lost.then((info) => {
      if (this.destroyed || this.gpu !== gpu || info.reason === "destroyed") return;
      void this.recover(`GPU device lost (${info.reason}): ${info.message}`);
    });
  }

  /** Rebuild the device and pipelines a few times before giving up and letting the host fall back. */
  private async recover(cause: string): Promise<void> {
    this.loop.stop();
    this.renderer = null;
    this.fx = null;
    this.glyphs = null;
    this.gpu = null;
    while (!this.destroyed && this.recoveries < MAX_RECOVERIES) {
      this.recoveries += 1;
      await new Promise((resolve) => setTimeout(resolve, 400 * 2 ** (this.recoveries - 1)));
      if (this.destroyed || !this.canvas) return;
      try {
        await this.createGpu();
        if (this.destroyed) return;
        this.frame(0.016, false);
        this.syncLoop();
        return;
      } catch (error) {
        console.warn(`GPU recovery attempt ${this.recoveries} failed`, error);
      }
    }
    if (!this.destroyed) this.host.failed(cause);
  }
}
