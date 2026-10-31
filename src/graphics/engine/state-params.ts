import type { AgentVisualState } from "../protocol";

/**
 * Shader parameters for each agent state, and the smoothing that moves between them.
 *
 * Pure and renderer-independent so it is unit-tested without a GPU. Each state is a direct
 * reflection of a real agent event: nothing here invents "thinking" activity the backend did not
 * report.
 */
export interface VisualParams {
  /** Animation speed multiplier (accumulates into phase). */
  speed: number;
  /** Strength of the flowing domain warp. */
  flow: number;
  /** Slow breathing amplitude (the "thinking" pulse). */
  pulse: number;
  /** Drifting particle density, used during tool execution. */
  particles: number;
  tint: readonly [number, number, number];
  /** How far the colours lean toward `tint`. */
  tintAmount: number;
}

const NO_TINT = [0, 0, 0] as const;

export const STATE_PARAMS: Record<AgentVisualState, VisualParams> = {
  idle: { speed: 0.25, flow: 0.5, pulse: 0, particles: 0, tint: NO_TINT, tintAmount: 0 },
  thinking: {
    speed: 0.5,
    flow: 0.6,
    pulse: 0.8,
    particles: 0,
    tint: [0.45, 0.6, 1.0],
    tintAmount: 0.18,
  },
  streaming: { speed: 1.0, flow: 1.0, pulse: 0, particles: 0, tint: NO_TINT, tintAmount: 0 },
  tool: {
    speed: 0.7,
    flow: 0.8,
    pulse: 0.2,
    particles: 1.0,
    tint: [0.2, 0.9, 0.8],
    tintAmount: 0.3,
  },
  "awaiting-approval": {
    speed: 0.06,
    flow: 0.3,
    pulse: 0,
    particles: 0,
    tint: [1.0, 0.72, 0.25],
    tintAmount: 0.3,
  },
  completed: {
    speed: 0.8,
    flow: 0.9,
    pulse: 0,
    particles: 0.4,
    tint: [0.35, 0.9, 0.55],
    tintAmount: 0.25,
  },
  error: {
    speed: 0.15,
    flow: 0.3,
    pulse: 0,
    particles: 0,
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
      speed: approach(c.speed, t.speed, dtSeconds, r),
      flow: approach(c.flow, t.flow, dtSeconds, r),
      pulse: approach(c.pulse, t.pulse, dtSeconds, r),
      particles: approach(c.particles, t.particles, dtSeconds, r),
      tint: [
        approach(c.tint[0], t.tint[0], dtSeconds, r),
        approach(c.tint[1], t.tint[1], dtSeconds, r),
        approach(c.tint[2], t.tint[2], dtSeconds, r),
      ],
      tintAmount: approach(c.tintAmount, t.tintAmount, dtSeconds, r),
    };
    if (animate) this.phase += dtSeconds * this.current.speed;
    return this.current;
  }
}
