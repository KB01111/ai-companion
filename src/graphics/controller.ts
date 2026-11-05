import { GraphicsEngine } from "./engine/engine";
import type { AgentVisualState, FromWorker, RendererConfig, ToWorker } from "./protocol";
import type { GraphicsStatus } from "./status";

type StatusPatch = Partial<GraphicsStatus>;

const WORKER_START_TIMEOUT_MS = 8000;

/**
 * The main-thread side of the graphics subsystem. React tells it *what* changed (state, config,
 * visibility); it owns *how*: picking a worker or main-thread renderer from runtime capability
 * checks, resizing, DPR changes, and falling back to CSS if the GPU path fails.
 *
 * React never touches the render loop; this class only forwards small messages.
 */
export class GraphicsController {
  private canvas: HTMLCanvasElement | null = null;
  private worker: Worker | null = null;
  private engine: GraphicsEngine | null = null;
  private config: RendererConfig;
  private visual: AgentVisualState = "idle";
  private suspended = false;
  private destroyed = false;
  private resizeObserver: ResizeObserver | null = null;
  private resizeFrame = 0;
  private stopDprWatch: (() => void) | null = null;
  /** Settles a pending worker handshake; set only while one is in flight. */
  private abortStartup: (() => void) | null = null;

  constructor(
    private readonly container: HTMLElement,
    config: RendererConfig,
    private readonly onStatus: (patch: StatusPatch) => void,
  ) {
    this.config = config;
  }

  async start(): Promise<void> {
    if (!globalThis.navigator?.gpu) {
      this.fallback("WebGPU is not available in this WebView.", false);
      return;
    }
    this.onStatus({ webgpuAvailable: true, failure: undefined });

    const canUseWorker =
      typeof Worker !== "undefined" &&
      typeof OffscreenCanvas !== "undefined" &&
      "transferControlToOffscreen" in HTMLCanvasElement.prototype;
    if (canUseWorker && (await this.startInWorker())) return;
    if (this.destroyed) return;
    await this.startOnMainThread();
  }

  setVisual(state: AgentVisualState): void {
    this.visual = state;
    this.send({ t: "visual", state });
  }

  setConfig(config: RendererConfig): void {
    this.config = config;
    this.send({ t: "config", config });
  }

  setSuspended(suspended: boolean): void {
    this.suspended = suspended;
    this.onStatus({ suspended });
    this.send({ t: suspended ? "suspend" : "resume" });
    if (suspended) cancelAnimationFrame(this.resizeFrame);
    else this.scheduleResize();
  }

  destroy(): void {
    this.destroyed = true;
    this.abortStartup?.();
    this.teardownRenderer();
    this.resizeObserver?.disconnect();
    this.stopDprWatch?.();
    cancelAnimationFrame(this.resizeFrame);
  }

  // -- startup paths --------------------------------------------------------------------------

  private async startInWorker(): Promise<boolean> {
    const canvas = this.newCanvas();
    const offscreen = canvas.transferControlToOffscreen();
    const worker = new Worker(new URL("./workers/render.worker.ts", import.meta.url), {
      type: "module",
    });
    this.worker = worker;

    const outcome = await new Promise<{ adapter: string } | { error: string }>((resolve) => {
      let settled = false;
      const settle = (value: { adapter: string } | { error: string }) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        this.abortStartup = null;
        resolve(value);
      };
      this.abortStartup = () => settle({ error: "The graphics controller was destroyed." });
      const timer = setTimeout(
        () => settle({ error: "The graphics worker did not start in time." }),
        WORKER_START_TIMEOUT_MS,
      );

      worker.onmessage = (event: MessageEvent<FromWorker>) => {
        const msg = event.data;
        // The startup handshake always settles. Everything else is dropped once the controller is
        // destroyed or the worker replaced: it lingers briefly, and its queued messages must not
        // overwrite the status the host has already reset.
        const live = !this.destroyed && this.worker === worker;
        if (msg.t === "ready") settle({ adapter: msg.adapter });
        else if (msg.t === "failed") {
          if (!settled) settle({ error: msg.message });
          else if (live) this.fallback(msg.message, true); // lost after startup, beyond recovery
        } else if (live) this.onStatus(msg.metrics);
      };
      worker.onerror = (event) => {
        const message = event.message || "The graphics worker crashed.";
        if (!settled) settle({ error: message });
        else if (!this.destroyed && this.worker === worker) this.fallback(message, true);
      };

      const { width, height } = this.deviceSize();
      if (this.suspended) this.post({ t: "suspend" });
      this.post({ t: "init", canvas: offscreen, width, height, config: this.config }, [offscreen]);
    });

    if (this.destroyed) return true;
    if ("error" in outcome) {
      // The canvas was consumed by the transfer; discard it and let the caller try the main thread.
      worker.terminate();
      this.worker = null;
      canvas.remove();
      this.canvas = null;
      this.onStatus({ failure: outcome.error });
      return false;
    }
    this.onReady("webgpu-worker", outcome.adapter);
    return true;
  }

  private async startOnMainThread(): Promise<void> {
    const canvas = this.newCanvas();
    const engine = new GraphicsEngine({
      metrics: (m) => this.onStatus(m),
      failed: (message) => this.fallback(message, true),
    });
    this.engine = engine;
    if (this.suspended) engine.suspend();
    try {
      const { adapter } = await engine.init(canvas, this.deviceSize(), this.config);
      if (this.destroyed) {
        engine.destroy();
        return;
      }
      this.onReady("webgpu-main", adapter);
    } catch (error) {
      engine.destroy();
      this.engine = null;
      canvas.remove();
      this.canvas = null;
      this.fallback(error instanceof Error ? error.message : String(error), false);
    }
  }

  private onReady(mode: "webgpu-worker" | "webgpu-main", adapter: string): void {
    this.onStatus({ mode, adapter, failure: undefined });
    this.send({ t: "visual", state: this.visual });
    if (this.suspended) this.send({ t: "suspend" });
    this.resizeObserver = new ResizeObserver(() => this.scheduleResize());
    this.resizeObserver.observe(this.container);
    this.watchDpr();
  }

  // -- plumbing -------------------------------------------------------------------------------

  private newCanvas(): HTMLCanvasElement {
    const canvas = document.createElement("canvas");
    canvas.className = "absolute inset-0 h-full w-full";
    canvas.setAttribute("aria-hidden", "true");
    this.container.prepend(canvas);
    this.canvas = canvas;
    return canvas;
  }

  private deviceSize(): { width: number; height: number } {
    const rect = this.container.getBoundingClientRect();
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    return {
      width: Math.max(1, Math.round(rect.width * dpr)),
      height: Math.max(1, Math.round(rect.height * dpr)),
    };
  }

  private scheduleResize(): void {
    cancelAnimationFrame(this.resizeFrame);
    if (this.suspended || this.destroyed) return;
    this.resizeFrame = requestAnimationFrame(() => {
      const { width, height } = this.deviceSize();
      this.send({ t: "resize", width, height });
    });
  }

  /** Moving the window to a monitor with a different scale factor changes `devicePixelRatio`. */
  private watchDpr(): void {
    this.stopDprWatch?.();
    const query = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
    const onChange = () => {
      this.scheduleResize();
      this.watchDpr();
    };
    query.addEventListener("change", onChange, { once: true });
    this.stopDprWatch = () => query.removeEventListener("change", onChange);
  }

  private send(msg: ToWorker): void {
    if (this.worker) {
      this.post(msg);
      return;
    }
    const engine = this.engine;
    if (!engine) return;
    switch (msg.t) {
      case "visual":
        engine.setVisual(msg.state);
        break;
      case "config":
        engine.setConfig(msg.config);
        break;
      case "resize":
        engine.resize(msg.width, msg.height);
        break;
      case "suspend":
        engine.suspend();
        break;
      case "resume":
        engine.resume();
        break;
      default:
        break;
    }
  }

  private post(msg: ToWorker, transfer: Transferable[] = []): void {
    this.worker?.postMessage(msg, transfer);
  }

  private teardownRenderer(): void {
    if (this.worker) {
      this.post({ t: "destroy" });
      const worker = this.worker;
      setTimeout(() => worker.terminate(), 200);
      this.worker = null;
    }
    this.engine?.destroy();
    this.engine = null;
    this.canvas?.remove();
    this.canvas = null;
  }

  /** WebGPU is unusable: show the CSS background and stop all GPU work. */
  private fallback(reason: string, available: boolean): void {
    this.teardownRenderer();
    this.onStatus({
      mode: "css-fallback",
      webgpuAvailable: available,
      failure: reason,
      fps: 0,
      frameMs: 0,
      quality: 0,
    });
  }
}
