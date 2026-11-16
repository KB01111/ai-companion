import { describe, expect, it } from "vitest";

import { approach, EffectSmoother, StateSmoother, STATE_PARAMS } from "./state-params";
import type { AgentVisualState } from "../protocol";

const ALL_STATES = Object.keys(STATE_PARAMS) as AgentVisualState[];

describe("approach", () => {
  it("moves toward the target without overshooting", () => {
    let v = 0;
    for (let i = 0; i < 100; i++) {
      const next = approach(v, 1, 0.016, 3.5);
      expect(next).toBeGreaterThanOrEqual(v);
      expect(next).toBeLessThanOrEqual(1);
      v = next;
    }
    expect(v).toBeGreaterThan(0.99);
  });

  it("does not move when no time has passed, or when time runs backwards", () => {
    expect(approach(0.3, 1, 0, 3.5)).toBe(0.3);
    expect(approach(0.3, 1, -5, 3.5)).toBe(0.3);
  });

  it("feels the same at 30 and at 240 frames per second", () => {
    const at = (fps: number) => {
      let v = 0;
      for (let i = 0; i < fps / 2; i++) v = approach(v, 1, 1 / fps, 3.5); // half a second
      return v;
    };
    expect(at(30)).toBeCloseTo(at(240), 6);
  });
});

describe("StateSmoother", () => {
  it("starts idle and converges on the requested state", () => {
    const s = new StateSmoother();
    expect(s.params.pulse).toBe(0);
    s.setState("thinking");
    for (let i = 0; i < 300; i++) s.step(1 / 60);
    expect(s.params.pulse).toBeCloseTo(STATE_PARAMS.thinking.pulse, 2);
    expect(s.params.tint[2]).toBeCloseTo(STATE_PARAMS.thinking.tint[2], 2);
  });

  it("changes gradually: one frame after a switch is nowhere near the new state", () => {
    const s = new StateSmoother();
    s.setState("tool");
    const p = s.step(1 / 60);
    const gap = STATE_PARAMS.tool.particles - STATE_PARAMS.idle.particles;
    expect(p.particles).toBeGreaterThan(STATE_PARAMS.idle.particles);
    expect(p.particles - STATE_PARAMS.idle.particles).toBeLessThan(gap * 0.2);
  });

  it("lets the bubbles rise on their own clock, and holds them still without animation", () => {
    const s = new StateSmoother();
    s.step(1, true);
    expect(s.bubblePhase).toBeGreaterThan(0);
    const before = s.bubblePhase;
    s.step(1, false);
    expect(s.bubblePhase).toBe(before);
  });

  it("accumulates phase from speed, so changing speed never makes the picture jump", () => {
    const s = new StateSmoother();
    s.setState("streaming");
    let last = s.phase;
    for (let i = 0; i < 120; i++) {
      s.step(1 / 60);
      expect(s.phase).toBeGreaterThanOrEqual(last);
      expect(s.phase - last).toBeLessThan(0.05); // a small step every frame, never a jump
      last = s.phase;
    }
  });

  it("holds the picture still when asked not to animate (reduced motion)", () => {
    const s = new StateSmoother();
    s.step(0.5, false);
    expect(s.phase).toBe(0);
  });
});

describe("agent visual states", () => {
  it.each(ALL_STATES)("%s has parameters inside the ranges the shader expects", (state) => {
    const p = STATE_PARAMS[state];
    for (const v of [
      p.speed,
      p.flow,
      p.pulse,
      p.particles,
      p.bubbleSpeed,
      p.tintAmount,
      ...p.tint,
    ]) {
      expect(v).toBeGreaterThanOrEqual(0);
      expect(v).toBeLessThanOrEqual(1);
    }
  });

  it("awaiting approval is the calmest state, so a pending question reads as paused", () => {
    const calmest = ALL_STATES.reduce((a, b) =>
      STATE_PARAMS[a].speed <= STATE_PARAMS[b].speed ? a : b,
    );
    expect(calmest).toBe("awaiting-approval");
  });

  it("always shows some bubbles, most while a tool runs and fewest when paused or failed", () => {
    for (const s of ALL_STATES) expect(STATE_PARAMS[s].particles).toBeGreaterThan(0);
    const busiest = ALL_STATES.reduce((a, b) =>
      STATE_PARAMS[a].particles >= STATE_PARAMS[b].particles ? a : b,
    );
    expect(busiest).toBe("tool");
    for (const s of ["awaiting-approval", "error"] as const) {
      expect(STATE_PARAMS[s].particles).toBeLessThan(STATE_PARAMS.idle.particles);
    }
  });
});

describe("EffectSmoother", () => {
  const run = (e: EffectSmoother, seconds: number) => {
    for (let i = 0; i < seconds * 60; i++) e.step(1 / 60);
  };

  it("fades an effect in from nothing", () => {
    const e = new EffectSmoother();
    e.set(1);
    e.step(1 / 60);
    expect(e.id).toBe(1);
    expect(e.amount).toBeGreaterThan(0);
    expect(e.amount).toBeLessThan(0.1);
    run(e, 3);
    expect(e.amount).toBeGreaterThan(0.99);
  });

  it("fades the current effect out before the next one starts", () => {
    const e = new EffectSmoother();
    e.set(1);
    run(e, 3);
    e.set(2);
    e.step(1 / 60);
    expect(e.id).toBe(1); // still fading out
    run(e, 3);
    expect(e.id).toBe(2);
    expect(e.amount).toBeGreaterThan(0.9);
  });

  it("jumps straight to the wanted effect when not animating", () => {
    const e = new EffectSmoother();
    e.set(3);
    e.step(0, false);
    expect([e.id, e.amount]).toEqual([3, 1]);
    e.set(0);
    e.step(0, false);
    expect([e.id, e.amount]).toEqual([0, 0]);
  });
});
