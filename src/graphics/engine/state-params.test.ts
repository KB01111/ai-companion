import { describe, expect, it } from "vitest";

import { approach, StateSmoother, STATE_PARAMS } from "./state-params";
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
    expect(p.particles).toBeGreaterThan(0);
    expect(p.particles).toBeLessThan(STATE_PARAMS.tool.particles * 0.2);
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
    for (const v of [p.speed, p.flow, p.pulse, p.particles, p.tintAmount, ...p.tint]) {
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

  it("only the tool state shows particles beyond the brief completion flourish", () => {
    expect(STATE_PARAMS.tool.particles).toBe(1);
    for (const s of ["idle", "thinking", "streaming", "awaiting-approval", "error"] as const) {
      expect(STATE_PARAMS[s].particles).toBe(0);
    }
  });
});
