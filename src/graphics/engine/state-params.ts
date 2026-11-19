import type { AgentVisualState } from "../protocol";

/**
 * Shader parameters for each agent state, and the smoothing that moves between them.
 *
 * Pure and renderer-independent so it is unit-tested without a GPU. Each state is a direct
 * reflection of a real agent event: nothing here invents "thinking" activity the backend did not
 * report.
 */
export interface VisualParams {
  /** How fast the glyph rain falls, relative to its resting pace (approval holds it nearly still). */
  rain: number;
  /** Animation speed multiplier (accumulates into phase). */
  speed: number;
  /** Strength of the flowing domain warp. */
  flow: number;
  /** Slow breathing amplitude (the "thinking" pulse). */
  pulse: number;
  /** How many bubbles are out: always some, more while the assistant works. */
  particles: number;
  /** How fast the bubbles rise; integrated separately so they never jump with the curtains. */
  bubbleSpeed: number;
  tint: readonly [number, number, number];
  /** How far the colours lean toward `tint`. */
  tintAmount: number;
}

const NO_TINT = [0, 0, 0] as const;

export const STATE_PARAMS: Record<AgentVisualState, VisualParams> = {
  idle: {
    rain: 1.0,
    speed: 0.25,
    flow: 0.5,
    pulse: 0,
    particles: 0.35,
    bubbleSpeed: 0.35,
    tint: NO_TINT,
    tintAmount: 0,
  },
  thinking: {
    rain: 1.15,
    speed: 0.5,
    flow: 0.6,
    pulse: 0.8,
    particles: 0.55,
    bubbleSpeed: 0.5,
    tint: [0.45, 0.6, 1.0],
    tintAmount: 0.18,
  },
  streaming: {
    rain: 1.6,
    speed: 1.0,
    flow: 1.0,
    pulse: 0,
    particles: 0.7,
    bubbleSpeed: 0.6,
    tint: NO_TINT,
    tintAmount: 0,
  },
  tool: {
    rain: 1.35,
    speed: 0.7,
    flow: 0.8,
    pulse: 0.2,
    particles: 1.0,
    bubbleSpeed: 0.9,
    tint: [0.2, 0.9, 0.8],
    tintAmount: 0.3,
  },
  "awaiting-approval": {
    rain: 0.22,
    speed: 0.06,
    flow: 0.3,
    pulse: 0,
    particles: 0.25,
    bubbleSpeed: 0.15,
    tint: [1.0, 0.72, 0.25],
    tintAmount: 0.3,
  },
  completed: {
    rain: 1.5,
    speed: 0.8,
    flow: 0.9,
    pulse: 0,
    particles: 0.85,
    bubbleSpeed: 1.0,
    tint: [0.35, 0.9, 0.55],
    tintAmount: 0.25,
  },
  error: {
    rain: 0.35,
    speed: 0.15,
    flow: 0.3,
    pulse: 0,
    particles: 0.15,
    bubbleSpeed: 0.2,
    tint: [1.0, 0.35, 0.35],
    tintAmount: 0.35,
  },
};

/** Frame-rate independent exponential approach: the same feel at 30 and at 240 FPS. */
export function approach(
  current: number,
  target: number,
  dtSeconds: number,
  ratePerSecond: number,
): number {
  const k = 1 - Math.exp(-Math.max(0, dtSeconds) * ratePerSecond);
  return current + (target - current) * k;
}

export class StateSmoother {
  private current: VisualParams = { ...STATE_PARAMS.idle };
  private target: VisualParams = STATE_PARAMS.idle;
  /** Accumulated animation phase; integrating speed avoids a jump when the speed changes. */
  phase = 0;
  /** The bubbles' own accumulated phase. */
  bubblePhase = 0;

  constructor(private readonly rate = 3.5) {}

  setState(state: AgentVisualState): void {
    this.target = STATE_PARAMS[state];
  }

  get params(): Readonly<VisualParams> {
    return this.current;
  }

  /** Advance by `dtSeconds`; returns the parameters to render with. */
  step(dtSeconds: number, animate = true): Readonly<VisualParams> {
    const c = this.current;
    const t = this.target;
    const r = this.rate;
    this.current = {
      rain: approach(c.rain, t.rain, dtSeconds, r),
      speed: approach(c.speed, t.speed, dtSeconds, r),
      flow: approach(c.flow, t.flow, dtSeconds, r),
      pulse: approach(c.pulse, t.pulse, dtSeconds, r),
      particles: approach(c.particles, t.particles, dtSeconds, r),
      bubbleSpeed: approach(c.bubbleSpeed, t.bubbleSpeed, dtSeconds, r),
      tint: [
        approach(c.tint[0], t.tint[0], dtSeconds, r),
        approach(c.tint[1], t.tint[1], dtSeconds, r),
        approach(c.tint[2], t.tint[2], dtSeconds, r),
      ],
      tintAmount: approach(c.tintAmount, t.tintAmount, dtSeconds, r),
    };
    if (animate) {
      this.phase += dtSeconds * this.current.speed;
      this.bubblePhase += dtSeconds * this.current.bubbleSpeed;
    }
    return this.current;
  }
}

/**
 * Eases a tool-specific effect in and out. A new effect only replaces the current one once that
 * has faded out, so two effects never pop into each other.
 */
export class EffectSmoother {
  /** The effect being drawn (an ACTIVITY_INDEX value; 0 = none). */
  id = 0;
  /** How strongly it is drawn, 0..1. */
  amount = 0;
  private wanted = 0;

  constructor(
    private readonly fadeIn = 2.2,
    private readonly fadeOut = 3.5,
  ) {}

  set(id: number): void {
    this.wanted = id;
  }

  /** Advance by `dtSeconds`; with `animate` false, jump straight to the wanted effect. */
  step(dtSeconds: number, animate = true): void {
    if (!animate) {
      this.id = this.wanted;
      this.amount = this.wanted === 0 ? 0 : 1;
      return;
    }
    if (this.id !== this.wanted) {
      // Fade the old effect out first; swap once it is (nearly) gone.
      if (this.amount >= 0.02) {
        this.amount = approach(this.amount, 0, dtSeconds, this.fadeOut);
        if (this.amount >= 0.02) return;
      }
      this.id = this.wanted;
      this.amount = 0;
    }
    this.amount = approach(this.amount, this.id === 0 ? 0 : 1, dtSeconds, this.fadeIn);
  }
}
