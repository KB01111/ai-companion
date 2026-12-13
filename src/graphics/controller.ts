import { GraphicsEngine } from "./engine/engine";
import { fxRegistry, measureRegions } from "./fx-regions";
import type {
  AgentVisualState,
  CalmRect,
  FromWorker,
  RendererConfig,
  ToWorker,
  VisualActivity,
} from "./protocol";
import type { GraphicsStatus } from "./status";

type StatusPatch = Partial<GraphicsStatus>;

const WORKER_START_TIMEOUT_MS = 8000;
/** The pointer stops pulling on the background this long after the last movement. */
const POINTER_QUIET_MS = 4000;

/**
 * The main-thread side of the graphics subsystem. React tells it *what* changed (state, config,
 * visibility); it owns *how*: picking a worker or main-thread renderer from runtime capability
 * checks, resizing, DPR changes, and falling back to CSS if the GPU path fails.
 *
 * It manages up to three canvases: the aurora behind the content and, when an overlay container is
 * given, a transparent canvas above it for element effects. Both are drawn by one engine.
 *
 * React never touches the render loop; this class only forwards small messages.
 */
export class GraphicsController {
  private canvas: HTMLCanvasElement | null = null;
  private fxCanvas: HTMLCanvasElement | null = null;
  private glyphCanvas: HTMLCanvasElement | null = null;
  private worker: Worker | null = null;
  private engine: GraphicsEngine | null = null;
  private config: RendererConfig;
  private visual: AgentVisualState = "idle";
  private activity: VisualActivity = "none";
  private suspended = false;
  private destroyed = false;
  private resizeObserver: ResizeObserver | null = null;
  private resizeFrame = 0;
  private stopDprWatch: (() => void) | null = null;
  /** Settles a pending worker handshake; set only while one is in flight. */
  private abortStartup: (() => void) | null = null;
  private stopPointer: (() => void) | null = null;
  private stopRegions: (() => void) | null = null;
  private regionFrame = 0;
  private lastRegions = "";
  private stopCalm: (() => void) | null = null;
  private calmFrame = 0;
  private lastCalm = "";
  private pendingCalmSync: (() => void) | undefined;

  constructor(
    private readonly container: HTMLElement,
    config: RendererConfig,
    private readonly onStatus: (patch: StatusPatch) => void,
    /** Where the effects overlay canvas goes; omit to run the background only. */
    private readonly fxContainer: HTMLElement | null = null,
  ) {
    this.config = config;
  }

  async start(): Promise<void> {
    if (this.destroyed) return;
    if (!globalThis.navigator?.gpu) {
      this.fallback("WebGPU is not available in this WebView.", false);
      return;
    }
    this.onStatus({ webgpuAvailable: true, failure: undefined });

    const canUseWorker =
      typeof Worker !== "undefined" &&
      typeof OffscreenCanvas !== "undefined" &&
      "transferControlToOffscreen" in HTMLCanvasElement.prototype;
    if (canUseWorker) {
      try {
        if (await this.startInWorker()) return;
      } catch (error) {
        // Transfer, Worker construction and postMessage can throw before a handshake exists.
        // A transferred canvas cannot be reused by the main-thread fallback.
        this.abortStartup?.();
        this.worker?.terminate();
        this.worker = null;
        this.removeCanvases();
        if (this.destroyed) return;
        this.onStatus({ failure: error instanceof Error ? error.message : String(error) });
      }
    }
    if (this.destroyed) return;
    await this.startOnMainThread();
  }

  setVisual(state: AgentVisualState): void {
    this.visual = state;
    this.send({ t: "visual", state });
  }

  /** The running tool's kind, for tool-specific background effects ("none" when no tool runs). */
  setActivity(activity: VisualActivity): void {
    this.activity = activity;
    this.send({ t: "activity", activity });
  }

  setConfig(config: RendererConfig): void {
    this.config = config;
    this.send({ t: "config", config });
    this.scheduleRegions();
  }

  setSuspended(suspended: boolean): void {
    this.suspended = suspended;
    this.onStatus({ suspended });
    this.send({ t: suspended ? "suspend" : "resume" });
    if (suspended) {
      cancelAnimationFrame(this.resizeFrame);
      cancelAnimationFrame(this.regionFrame);
      this.regionFrame = 0;
    } else {
      this.scheduleResize();
      this.scheduleRegions();
      this.scheduleCalm();
    }
  }

  destroy(): void {
    this.destroyed = true;
    this.abortStartup?.();
    this.teardownRenderer();
    this.resizeObserver?.disconnect();
    this.stopDprWatch?.();
    this.stopPointer?.();
    this.stopRegions?.();
    this.stopCalm?.();
    cancelAnimationFrame(this.resizeFrame);
    cancelAnimationFrame(this.regionFrame);
    cancelAnimationFrame(this.calmFrame);
  }

  // -- startup paths --------------------------------------------------------------------------

  private async startInWorker(): Promise<boolean> {
    const canvas = this.newCanvas();
    const offscreen = canvas.transferControlToOffscreen();
    const fxCanvas = this.newFxCanvas();
    const fxOffscreen = fxCanvas?.transferControlToOffscreen();
    const glyphOffscreen = this.newGlyphCanvas().transferControlToOffscreen();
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
      this.post(
        {
          t: "init",
          canvas: offscreen,
          ...(fxOffscreen ? { fxCanvas: fxOffscreen } : {}),
          glyphCanvas: glyphOffscreen,
          width,
          height,
          config: this.config,
        },
        fxOffscreen ? [offscreen, glyphOffscreen, fxOffscreen] : [offscreen, glyphOffscreen],
      );
    });

    if (this.destroyed) return true;
    if ("error" in outcome) {
      // The canvases were consumed by the transfer; discard them and let the caller try the main thread.
      worker.terminate();
      this.worker = null;
      this.removeCanvases();
      this.onStatus({ failure: outcome.error });
      return false;
    }
    this.onReady("webgpu-worker", outcome.adapter);
    return true;
  }

  private async startOnMainThread(): Promise<void> {
    const canvas = this.newCanvas();
    const fxCanvas = this.newFxCanvas();
    const glyphCanvas = this.newGlyphCanvas();
    const engine = new GraphicsEngine({
      metrics: (m) => this.onStatus(m),
      failed: (message) => this.fallback(message, true),
    });
    this.engine = engine;
    if (this.suspended) engine.suspend();
    try {
      const { adapter } = await engine.init(
        canvas,
        this.deviceSize(),
        this.config,
        fxCanvas ?? undefined,
        glyphCanvas,
      );
      if (this.destroyed) {
        engine.destroy();
        return;
      }
      this.onReady("webgpu-main", adapter);
    } catch (error) {
      engine.destroy();
      this.engine = null;
      this.removeCanvases();
      // A controller destroyed mid-startup must not report a failure over its replacement's status.
      if (this.destroyed) return;
      this.fallback(error instanceof Error ? error.message : String(error), false);
    }
  }

  private onReady(mode: "webgpu-worker" | "webgpu-main", adapter: string): void {
    this.onStatus({ mode, adapter, failure: undefined });
    this.send({ t: "visual", state: this.visual });
    this.send({ t: "activity", activity: this.activity });
    if (this.suspended) this.send({ t: "suspend" });
    this.resizeObserver = new ResizeObserver(() => {
      this.scheduleResize();
      this.scheduleRegions();
      this.scheduleCalm();
    });
    this.resizeObserver.observe(this.container);
    this.watchDpr();
    this.watchPointer();
    if (this.fxCanvas) this.watchRegions();
    this.watchCalm();
  }

  // -- pointer and effect regions -------------------------------------------------------------

  /**
   * Forward the pointer, at most once per frame, so the background can lean toward it and the rain
   * near it is stirred.
   */
  private watchPointer(): void {
    let frame = 0;
    let queued = false;
    let quietTimer: ReturnType<typeof setTimeout> | undefined;
    /** The latest pointer position, in client coordinates. */
    let last = { x: 0, y: 0 };
    // The container box is read at most once per animation frame. `pointermove` can fire at a
    // kilohertz on a gaming mouse, and calling getBoundingClientRect() for each event forces a
    // synchronous layout that makes typing and scrolling stutter.
    const emit = (active: boolean) => {
      queued = false;
      const rect = this.container.getBoundingClientRect();
      if (rect.width < 1 || rect.height < 1) return;
      this.send({
        t: "pointer",
        pointer: {
          x: Math.min(1, Math.max(0, (last.x - rect.left) / rect.width)),
          y: Math.min(1, Math.max(0, (last.y - rect.top) / rect.height)),
          active,
        },
      });
    };
    const cancel = () => {
      if (!queued) return;
      cancelAnimationFrame(frame);
      frame = 0;
      queued = false;
    };
    const push = (active: boolean) => {
      // A frame still queued from an earlier move must not reactivate a pointer that has since
      // gone quiet or left the window.
      cancel();
      emit(active);
    };
    const track = (event: PointerEvent) => {
      last = { x: event.clientX, y: event.clientY };
      clearTimeout(quietTimer);
      quietTimer = setTimeout(() => push(false), POINTER_QUIET_MS);
    };
    const onMove = (event: PointerEvent) => {
      track(event);
      if (queued) return;
      queued = true;
      frame = requestAnimationFrame(() => {
        frame = 0;
        emit(true);
      });
    };
    const onLeave = () => {
      clearTimeout(quietTimer);
      push(false);
    };
    window.addEventListener("pointermove", onMove, { passive: true });
    document.documentElement.addEventListener("pointerleave", onLeave);
    this.stopPointer = () => {
      window.removeEventListener("pointermove", onMove);
      document.documentElement.removeEventListener("pointerleave", onLeave);
      cancelAnimationFrame(frame);
      clearTimeout(quietTimer);
    };
  }

  /** Keep the overlay's regions in step with the registered elements as they move and resize. */
  private watchRegions(): void {
    const elementObserver = new ResizeObserver(() => this.scheduleRegions());
    const observed = new Set<Element>();
    const sync = () => {
      const current = new Set<Element>(fxRegistry.list().map(([, entry]) => entry.element));
      for (const element of observed) {
        if (!current.has(element)) {
          elementObserver.unobserve(element);
          observed.delete(element);
        }
      }
      for (const element of current) {
        if (!observed.has(element)) {
          elementObserver.observe(element);
          observed.add(element);
        }
      }
      this.scheduleRegions();
    };
    const unsubscribe = fxRegistry.subscribe(sync);
    // Streaming text and sibling layout changes can move a same-size registered element.
    // Observe DOM changes as well as sizes, including in reduced-motion mode.
    const mutations = new MutationObserver(() => this.scheduleRegions());
    mutations.observe(document.body, {
      subtree: true,
      childList: true,
      characterData: true,
      attributes: true,
      attributeFilter: ["class", "style", "hidden"],
    });
    const onLayout = () => this.scheduleRegions();
    window.addEventListener("resize", onLayout);
    window.addEventListener("scroll", onLayout, { capture: true, passive: true });
    // Layout can shift without any element resizing (a panel sliding in), so re-measure when a
    // transition or animation ends.
    document.addEventListener("transitionend", onLayout, true);
    document.addEventListener("transitionrun", onLayout, true);
    document.addEventListener("animationstart", onLayout, true);
    document.addEventListener("animationend", onLayout, true);
    // The composer textarea autosizes on every keystroke, which can resize the shell faster
    // than ResizeObserver delivery; re-measure on input so the GPU rim tracks typing.
    document.addEventListener("input", onLayout, true);
    sync();
    this.stopRegions = () => {
      unsubscribe();
      elementObserver.disconnect();
      mutations.disconnect();
      cancelAnimationFrame(this.regionFrame);
      this.regionFrame = 0;
      this.lastRegions = "";
      window.removeEventListener("resize", onLayout);
      window.removeEventListener("scroll", onLayout, true);
      document.removeEventListener("transitionend", onLayout, true);
      document.removeEventListener("transitionrun", onLayout, true);
      document.removeEventListener("animationstart", onLayout, true);
      document.removeEventListener("animationend", onLayout, true);
      document.removeEventListener("input", onLayout, true);
    };
  }

  private scheduleRegions(): void {
    if (!this.fxCanvas || this.destroyed || this.suspended) return;
    // Coalesce notifications; do not postpone the measurement on every streaming mutation.
    if (this.regionFrame) return;
    this.regionFrame = requestAnimationFrame(() => {
      this.regionFrame = 0;
      if (this.destroyed || this.suspended || !this.fxCanvas) return;
      const rect = (this.fxContainer ?? this.container).getBoundingClientRect();
      const dpr = this.dpr();
      const regions = measureRegions(fxRegistry.list(), rect, dpr);
      const snapshot = JSON.stringify({ regions, dpr });
      if (snapshot !== this.lastRegions) {
        this.lastRegions = snapshot;
        this.send({ t: "regions", regions, dpr });
      }
      // Position changes during ancestor transforms do not resize or mutate the element.
      // Only track animations that can move a registered region, never idle logo keyframes.
      if (
        !this.config.reducedMotion &&
        document.getAnimations?.().some((animation) => {
          const target = (animation.effect as KeyframeEffect | null)?.target;
          return (
            animation.playState === "running" &&
            target instanceof Element &&
            fxRegistry.list().some(([, entry]) => target.contains(entry.element))
          );
        })
      )
        this.scheduleRegions();
    });
  }

  /**
   * Keep the rain's calm zone on the reading column (the element marked `data-rain-calm`). The
   * column can be replaced (a conversation switch, Settings) or move (the sidebar collapsing), so
   * it is looked up again on every layout change rather than held.
   */
  private watchCalm(): void {
    let observed: Element | null = null;
    const observer = new ResizeObserver(() => this.scheduleCalm());
    const syncColumn = () => {
      const column = document.querySelector("[data-rain-calm]");
      if (column !== observed) {
        if (observed) observer.unobserve(observed);
        if (column) observer.observe(column);
        observed = column;
      }
    };
    const onLayout = () => {
      if (this.destroyed || this.suspended) return;
      this.scheduleCalm(syncColumn);
    };
    const onMutation = (records: MutationRecord[]) => {
      if (this.destroyed || this.suspended) return;
      // Ignore pure text-node streaming mutations; only element additions/removals or
      // observed attribute changes can move or replace the calm column.
      const relevant = records.some(
        (record) =>
          record.type === "attributes" ||
          Array.from(record.addedNodes).some((node) => node.nodeType === Node.ELEMENT_NODE) ||
          Array.from(record.removedNodes).some((node) => node.nodeType === Node.ELEMENT_NODE),
      );
      if (relevant) this.scheduleCalm(syncColumn);
    };
    // Scrolling the thread moves the column's visible edge (its bottom meets the composer only
    // at the end of the conversation). scheduleCalm coalesces to one measure per frame and only
    // messages the renderer when the rectangle really moved.
    const onScroll = () => this.scheduleCalm();
    window.addEventListener("resize", onLayout);
    document.addEventListener("scroll", onScroll, { capture: true, passive: true });
    document.addEventListener("transitionend", onLayout, true);
    document.addEventListener("animationend", onLayout, true);
    const mutations = new MutationObserver(onMutation);
    mutations.observe(document.body, {
      childList: true,
      subtree: true,
      attributeFilter: ["hidden", "class", "data-rain-calm"],
    });
    syncColumn();
    this.scheduleCalm();
    this.stopCalm = () => {
      observer.disconnect();
      mutations.disconnect();
      window.removeEventListener("resize", onLayout);
      document.removeEventListener("scroll", onScroll, true);
      document.removeEventListener("transitionend", onLayout, true);
      document.removeEventListener("animationend", onLayout, true);
    };
  }

  private scheduleCalm(beforeMeasure?: () => void): void {
    if (this.destroyed || this.suspended) return;
    if (beforeMeasure) this.pendingCalmSync = beforeMeasure;
    if (this.calmFrame) return;
    this.calmFrame = requestAnimationFrame(() => {
      this.calmFrame = 0;
      const sync = this.pendingCalmSync;
      this.pendingCalmSync = undefined;
      sync?.();
      const rect = measureCalm(this.container, this.dpr());
      const key = rect ? rect.map((v) => Math.round(v)).join(",") : "";
      // Mutations fire constantly while text streams; only a real move is worth a message.
      if (key === this.lastCalm) return;
      this.lastCalm = key;
      this.send({ t: "calm", rect });
    });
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

  /** Sits directly above the aurora canvas and below everything else in the background layer. */
  private newGlyphCanvas(): HTMLCanvasElement {
    const canvas = document.createElement("canvas");
    canvas.className = "absolute inset-0 h-full w-full";
    canvas.setAttribute("aria-hidden", "true");
    this.canvas?.after(canvas);
    this.glyphCanvas = canvas;
    return canvas;
  }

  private newFxCanvas(): HTMLCanvasElement | null {
    if (!this.fxContainer) return null;
    const canvas = document.createElement("canvas");
    canvas.className = "absolute inset-0 h-full w-full";
    canvas.setAttribute("aria-hidden", "true");
    this.fxContainer.prepend(canvas);
    this.fxCanvas = canvas;
    return canvas;
  }

  private removeCanvases(): void {
    this.canvas?.remove();
    this.canvas = null;
    this.glyphCanvas?.remove();
    this.glyphCanvas = null;
    this.fxCanvas?.remove();
    this.fxCanvas = null;
  }

  private dpr(): number {
    return Math.min(window.devicePixelRatio || 1, 2);
  }

  private deviceSize(): { width: number; height: number } {
    const rect = this.container.getBoundingClientRect();
    const dpr = this.dpr();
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
      this.scheduleRegions();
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
      case "activity":
        engine.setActivity(msg.activity);
        break;
      case "pointer":
        engine.setPointer(msg.pointer);
        break;
      case "regions":
        engine.setRegions(msg.regions, msg.dpr);
        break;
      case "calm":
        engine.setCalm(msg.rect);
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
    this.removeCanvases();
  }

  /** WebGPU is unusable: show the CSS background and stop all GPU work. */
  private fallback(reason: string, available: boolean): void {
    this.teardownRenderer();
    this.stopPointer?.();
    this.stopPointer = null;
    this.stopRegions?.();
    this.stopRegions = null;
    this.stopCalm?.();
    this.stopCalm = null;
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

/**
 * The reading column as the rain sees it: the visible part of `[data-rain-calm]` in device pixels
 * of the background container, or null when there is no column on screen.
 */
export function measureCalm(container: HTMLElement, dpr: number): CalmRect | null {
  const column = document.querySelector("[data-rain-calm]");
  if (!column) return null;
  const box = container.getBoundingClientRect();
  const r = column.getBoundingClientRect();
  const x0 = Math.max(r.left, box.left) - box.left;
  const y0 = Math.max(r.top, box.top) - box.top;
  const x1 = Math.min(r.right, box.right) - box.left;
  const y1 = Math.min(r.bottom, box.bottom) - box.top;
  if (x1 - x0 < 1 || y1 - y0 < 1) return null;
  return [x0 * dpr, y0 * dpr, x1 * dpr, y1 * dpr];
}
