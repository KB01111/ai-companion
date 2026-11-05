/**
 * A requestAnimationFrame loop with a frame-rate cap.
 *
 * rAF fires at the display's refresh rate (60, 120, 240 Hz); a lower target simply skips ticks.
 * Works unchanged on the main thread and in a dedicated worker driving an OffscreenCanvas.
 */
export class FrameLoop {
  private handle: number | undefined;
  private last = 0;
  private lastTick = 0;
  private running = false;

  /**
   * @param onTick called on every rAF tick (even skipped ones) with the time since the previous
   *   tick in ms. That is the display/compositor cadence, which slips when the system is overloaded.
   */
  constructor(
    private readonly tick: (dtSeconds: number) => void,
    private readonly targetFps: () => number,
    private readonly onTick?: (tickMs: number) => void,
  ) {}

  get isRunning(): boolean {
    return this.running;
  }

  start(): void {
    if (this.running) return;
    this.running = true;
    this.last = performance.now();
    this.lastTick = 0;
    this.schedule();
  }

  stop(): void {
    this.running = false;
    if (this.handle !== undefined) {
      cancelFrame(this.handle);
      this.handle = undefined;
    }
  }

  private schedule(): void {
    this.handle = requestFrame(this.onFrame);
  }

  private readonly onFrame = (now: number): void => {
    if (!this.running) return;
    this.schedule();
    if (this.lastTick > 0) this.onTick?.(now - this.lastTick);
    this.lastTick = now;
    const interval = 1000 / Math.max(1, this.targetFps());
    // A millisecond of slack stops a 60 FPS cap from landing on every other 60 Hz tick.
    if (now - this.last < interval - 1) return;
    // Clamp so a long pause (backgrounded, debugger) does not become one huge animation step.
    const dt = Math.min((now - this.last) / 1000, 0.1);
    this.last = now;
    this.tick(dt);
  };
}

function requestFrame(cb: (now: number) => void): number {
  return typeof requestAnimationFrame === "function"
    ? requestAnimationFrame(cb)
    : (setTimeout(() => cb(performance.now()), 16) as unknown as number);
}

function cancelFrame(handle: number): void {
  if (typeof cancelAnimationFrame === "function") cancelAnimationFrame(handle);
  else clearTimeout(handle);
}
