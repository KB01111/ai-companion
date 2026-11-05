import type { AgentVisualState, CanvasLike, Metrics, RendererConfig } from "../protocol";

import { FrameLoop } from "./frame-loop";
import { QualityTuner } from "./quality-tuner";
import { AuroraRenderer } from "./renderer";
import { StateSmoother } from "./state-params";

export interface EngineHost {
  metrics(metrics: Metrics): void;
  /** The GPU path cannot continue (device lost beyond recovery). The host should fall back. */
  failed(message: string): void;
}

const MAX_RECOVERIES = 3;
const REPORT_EVERY_MS = 500;

/**
 * The renderer, its animation loop and state smoothing. It runs identically on the main thread and
 * inside the worker; neither React nor the DOM is involved, so rendering cost never depends on the
 * UI re-rendering.
 */
export class GraphicsEngine {
  private renderer: AuroraRenderer | null = null;
  private canvas: CanvasLike | null = null;
  private config: RendererConfig | null = null;
  private size = { width: 1, height: 1 };
  private readonly smoother = new StateSmoother();
  private readonly tuner = new QualityTuner();
  private readonly loop: FrameLoop;
  private suspended = false;
  private destroyed = false;
  private recoveries = 0;

  private frames = 0;
  private cpuMsTotal = 0;
  private lastReport = 0;
  private lastMetrics = { fps: 0, frameMs: 0 };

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
  ): Promise<{ adapter: string }> {
    this.canvas = canvas;
    this.config = config;
    this.size = size;
    this.applySize();
    this.renderer = await AuroraRenderer.create(canvas);
    this.watchForLoss(this.renderer);
    this.frame(0.016, false);
    this.syncLoop();
    return { adapter: this.renderer.adapterName };
  }

  setVisual(state: AgentVisualState): void {
    this.smoother.setState(state);
    if (this.isStatic()) {
      // No animation loop: jump straight to the new look and draw it once.
      this.smoother.step(10, false);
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
    this.renderer?.destroy();
    this.renderer = null;
    this.canvas = null;
  }

  private isStatic(): boolean {
    return this.config?.reducedMotion === true;
  }

  private syncLoop(): void {
    const shouldRun =
      this.renderer !== null && !this.suspended && !this.destroyed && !this.isStatic();
    if (shouldRun) {
      this.lastReport = performance.now();
      this.tuner.reset();
      this.loop.start();
    } else {
      this.loop.stop();
    }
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
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;
  }

  private frame(dt: number, animate: boolean): void {
    const renderer = this.renderer;
    const config = this.config;
    const canvas = this.canvas;
    if (!renderer || !config || !canvas || this.destroyed || this.suspended) return;

    const started = performance.now();
    const p = this.smoother.step(dt, animate && !config.reducedMotion);
    try {
      renderer.draw({
        width: canvas.width,
        height: canvas.height,
        phase: this.smoother.phase,
        intensity: config.intensity,
        flow: p.flow,
        pulse: p.pulse,
        particles: p.particles,
        tint: p.tint,
        tintAmount: p.tintAmount,
        light: config.light,
        octaves: this.tuner.current.octaves,
      });
    } catch (error) {
      // A thrown draw means the device is gone or the canvas became invalid; recovery runs from the
      // device-lost promise, so just stop this frame.
      console.warn("aurora draw failed", error);
      return;
    }
    this.record(started, animate);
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
    if (!this.tuner.record(tickMs)) return;
    this.applySize();
    this.host.metrics({ ...this.lastMetrics, quality: this.tuner.level });
  }

  private watchForLoss(renderer: AuroraRenderer): void {
    void renderer.lost.then((info) => {
      if (this.destroyed || this.renderer !== renderer || info.reason === "destroyed") return;
      void this.recover(`GPU device lost (${info.reason}): ${info.message}`);
    });
  }

  /** Rebuild the device and pipeline a few times before giving up and letting the host fall back. */
  private async recover(cause: string): Promise<void> {
    this.loop.stop();
    this.renderer = null;
    while (!this.destroyed && this.recoveries < MAX_RECOVERIES) {
      this.recoveries += 1;
      await new Promise((resolve) => setTimeout(resolve, 400 * 2 ** (this.recoveries - 1)));
      if (this.destroyed || !this.canvas) return;
      try {
        const renderer = await AuroraRenderer.create(this.canvas);
        if (this.destroyed) {
          renderer.destroy();
          return;
        }
        this.renderer = renderer;
        this.watchForLoss(renderer);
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
