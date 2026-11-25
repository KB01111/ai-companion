/**
 * Automatic quality scaling driven by measured frame pacing.
 *
 * It watches the gap between consecutive requestAnimationFrame ticks. On a healthy system that gap
 * is the display's refresh interval (8.3 ms at 120 Hz, 16.7 ms at 60 Hz). When rendering overloads
 * the GPU or compositor the browser delivers ticks late, and the rolling average rises above that
 * baseline. The baseline is the fastest rolling average seen so far, so a 60 Hz display asked for
 * 144 FPS is *not* treated as overloaded: the hardware limit is not a quality problem.
 *
 * Pure and clock-free (callers pass the measured intervals) so it is unit-tested without a GPU.
 */

export interface QualityLevel {
  /** Multiplier on the profile's render resolution scale. */
  scale: number;
  /** Noise octaves in the aurora shader (the main per-pixel cost). */
  octaves: number;
  /** Depth layers of glyph rain (1 to 3); the small far layer goes first, then the soft near one. */
  rainLayers: number;
}

/** Index 0 is full quality. Each step trades detail for frame time. */
export const QUALITY_LEVELS: readonly QualityLevel[] = [
  { scale: 1, octaves: 4, rainLayers: 3 },
  { scale: 0.85, octaves: 4, rainLayers: 3 },
  { scale: 0.7, octaves: 3, rainLayers: 2 },
  { scale: 0.55, octaves: 2, rainLayers: 2 },
  // 120/240 Hz leaves only 8.3/4.2 ms for a full-screen procedural shader on a laptop GPU. The
  // lowest step gives up resolution and noise detail so the frame rate (and the UI's own
  // compositing) can be held instead of leaving the GPU saturated.
  { scale: 0.4, octaves: 1, rainLayers: 1 },
];

const WINDOW = 90;
/** Display intervals below this are timer artifacts, not a 500+ Hz panel, and must not set the baseline. */
const MIN_TICK_MS = 1.5;
/** Rolling average this far above the baseline counts as dropped pacing. */
const SLIP_RATIO = 1.3;
/** Consecutive slipping windows before stepping down (avoids reacting to a one-off hitch). */
const SLIPS_TO_DEGRADE = 2;
/** A window this far above the baseline is severe: step down at once instead of waiting again. */
const SEVERE_SLIP_RATIO = 3;
/** Consecutive healthy windows before trying one step back up. */
const HEALTHY_TO_RECOVER = 12;
/** Healthy windows after a step up before it counts as stable (resets the backoff). */
const HEALTHY_TO_PROVE_STABLE = 3;
/** Each failed recovery doubles how long to wait before trying again. */
const MAX_RECOVERY_BACKOFF = 8;

export class QualityTuner {
  private readonly samples: number[] = [];
  private sum = 0;
  private baseline = Infinity;
  private slips = 0;
  private healthy = 0;
  private backoff = 1;
  /** A step up was taken recently and has not yet proven stable. */
  private probing = false;
  level = 0;

  /** Feed one rAF tick interval in ms. Returns true when `level` changed. */
  record(tickMs: number): boolean {
    // Ignore the gap after a suspend/resume or a debugger pause: it says nothing about load.
    if (!Number.isFinite(tickMs) || tickMs <= MIN_TICK_MS || tickMs > 250) return false;
    this.samples.push(tickMs);
    this.sum += tickMs;
    if (this.samples.length < WINDOW) return false;

    const average = this.sum / this.samples.length;
    this.samples.length = 0;
    this.sum = 0;
    this.baseline = Math.min(this.baseline, average);
    if (average <= this.baseline * SLIP_RATIO) return this.onHealthy();
    // A 240 Hz display rendering at 60 FPS is a 4x slip: waiting for a second window would make
    // the user watch the lag for another 1.5 s. Mild slips still need two windows.
    return this.onSlip(average > this.baseline * SEVERE_SLIP_RATIO);
  }

  /** A window ran slow. Returns true when this steps quality down. */
  private onSlip(severe: boolean): boolean {
    this.healthy = 0;
    this.slips += 1;
    if (this.slips < (severe ? 1 : SLIPS_TO_DEGRADE) || this.level >= QUALITY_LEVELS.length - 1) {
      return false;
    }
    this.slips = 0;
    // If we only just recovered and it slipped again, that step up was too optimistic.
    if (this.probing) this.backoff = Math.min(this.backoff * 2, MAX_RECOVERY_BACKOFF);
    this.probing = false;
    this.level += 1;
    return true;
  }

  /** A window ran at the baseline. Returns true when this steps quality back up. */
  private onHealthy(): boolean {
    this.slips = 0;
    this.healthy += 1;
    if (this.probing && this.healthy >= HEALTHY_TO_PROVE_STABLE) {
      this.probing = false;
      this.backoff = 1;
    }
    if (this.level === 0 || this.healthy < HEALTHY_TO_RECOVER * this.backoff) return false;
    this.healthy = 0;
    this.level -= 1;
    this.probing = true;
    return true;
  }

  /**
   * The display's tick interval measured while the GPU was idle (the engine probes for a few
   * ticks when the loop starts). Establishing this before the first loaded window is what stops
   * a slow start from being mistaken for the display's own rate.
   */
  setDisplayInterval(tickMs: number): void {
    if (!Number.isFinite(tickMs) || tickMs <= MIN_TICK_MS || tickMs > 250) return;
    this.baseline = Math.min(this.baseline, tickMs);
    this.samples.length = 0;
    this.sum = 0;
    this.slips = 0;
    this.healthy = 0;
  }

  /**
   * Forget the measurements (but keep the current level), e.g. when the display cadence may have
   * changed (window moved to another monitor, canvas resized). Without this, a stale fastest-ever
   * baseline would make a slower display look like overload.
   */
  reset(): void {
    this.samples.length = 0;
    this.sum = 0;
    this.baseline = Infinity;
    this.slips = 0;
    this.healthy = 0;
  }

  get current(): QualityLevel {
    return QUALITY_LEVELS[this.level] ?? QUALITY_LEVELS[0]!;
  }
}
