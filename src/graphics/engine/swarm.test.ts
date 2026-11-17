import { describe, expect, it } from "vitest";

import { flatDot, globeDot, ihash, pcg, unwarp, warp, type WarpBall } from "./dot-field";
import {
  BALLS,
  formation,
  limbRadius,
  MAX_ACTIVE,
  MAX_CAPTURED,
  Swarm,
  SWARM_FLOATS,
  type SwarmFrame,
} from "./swarm";

const ASPECT = 1.6;
const DT = 1 / 60;
const away = { x: 0.5, y: 0.5, strength: 0, pressed: false };
const frame = (bp: number, time = bp): SwarmFrame => ({
  bp,
  time,
  aspect: ASPECT,
  density: 0.5,
  align: 0,
});

/** Advance the dot phase until some ball shows its full globe, and return it. */
function untilGlobe(swarm: Swarm): { bp: number; index: number } {
  for (let bp = 0; bp < 40; bp += 0.05) {
    swarm.step(DT, frame(bp), away, true);
    const index = swarm.balls.findIndex((b) => b.form > 0.99 && b.globe > 0.99);
    if (index >= 0) return { bp, index };
  }
  throw new Error("no globe formed");
}

describe("dot-field", () => {
  it("hashes integers deterministically into 0..1, matching the shader's PCG", () => {
    // PCG (Jarzynski & Olano) reference values, computed independently with exact integers.
    expect(pcg(0)).toBe(129708002);
    expect(pcg(1)).toBe(2831084092);
    expect(pcg(123456789)).toBe(4272394698);
    for (let i = -50; i < 50; i++) {
      const h = ihash(i, i * 7 - 3, 5);
      expect(h).toBeGreaterThanOrEqual(0);
      expect(h).toBeLessThan(1);
      expect(ihash(i, i * 7 - 3, 5)).toBe(h);
    }
    expect(ihash(1, 2, 0)).not.toBe(ihash(2, 1, 0));
  });

  it("inverts the ball warp", () => {
    const ball: WarpBall = {
      cx: 0.5,
      cy: 0.4,
      form: 0.8,
      swirl: 1.2,
      rb: 0.09,
      rcap: 0.15,
      rout: 0.21,
      globe: 0,
      spin: 0,
      tilt: 0,
      salt: 0,
    };
    for (let i = 0; i < 40; i++) {
      const a = i * 0.7;
      const r = (i / 40) * 0.25;
      const hx = 0.5 + Math.cos(a) * r;
      const hy = 0.4 + Math.sin(a) * r;
      const [sx, sy] = warp(hx, hy, ball);
      const [bx, by] = unwarp(sx, sy, ball);
      expect(bx).toBeCloseTo(hx, 5);
      expect(by).toBeCloseTo(hy, 5);
    }
  });

  it("puts globe dots on the globe's limb circle or inside it", () => {
    const swarm = new Swarm();
    const { index } = untilGlobe(swarm);
    const ball = swarm.balls[index]!;
    for (let jj = 0; jj < 16; jj++) {
      const dot = globeDot(ball, 0, jj);
      expect(Math.hypot(dot.x - ball.cx, dot.y - ball.cy)).toBeLessThanOrEqual(
        limbRadius(ball) + 1e-9,
      );
    }
  });
});

describe("formation", () => {
  it("drifts, gathers, holds, bursts past zero and settles back to scattered", () => {
    expect(formation(0)).toBe(0);
    expect(formation(0.14)).toBeGreaterThan(0.2);
    expect(formation(0.14)).toBeLessThan(0.8);
    expect(formation(0.3)).toBe(1);
    expect(Math.min(...[0.8, 0.81, 0.82, 0.83].map(formation))).toBeLessThan(-0.3);
    expect(formation(0.9999)).toBeCloseTo(0, 2);
  });

  it("is continuous across the cycle", () => {
    for (let ph = 0; ph < 0.999; ph += 0.001) {
      expect(Math.abs(formation(ph + 0.001) - formation(ph))).toBeLessThan(0.07);
    }
  });
});

describe("Swarm", () => {
  it("keeps every ball's warp inside its own third of the window", () => {
    const swarm = new Swarm();
    for (let bp = 0; bp < 60; bp += 0.37) {
      swarm.step(DT, frame(bp), away, false);
      swarm.balls.forEach((b, k) => {
        const w = ASPECT / BALLS;
        expect(b.cx - b.rout).toBeGreaterThanOrEqual(k * w - 1e-9);
        expect(b.cx + b.rout).toBeLessThanOrEqual((k + 1) * w + 1e-9);
        expect(b.rb).toBeLessThan(b.rcap);
        expect(b.rcap).toBeLessThan(b.rout);
      });
    }
  });

  it("only moves a ball to a new place while it is scattered", () => {
    const swarm = new Swarm();
    swarm.step(DT, frame(0), away, false);
    let prev = swarm.balls.map((b) => ({ ...b }));
    for (let bp = 0.01; bp < 60; bp += 0.01) {
      swarm.step(DT, frame(bp), away, false);
      swarm.balls.forEach((b, k) => {
        const before = prev[k]!;
        if (b.cx !== before.cx || b.cy !== before.cy) {
          expect(Math.abs(b.form)).toBeLessThan(1e-6);
          expect(Math.abs(before.form)).toBeLessThan(0.01);
        }
      });
      prev = swarm.balls.map((b) => ({ ...b }));
    }
  });

  it("pulls the dots near a hovering pointer toward it, each by its own amount", () => {
    const swarm = new Swarm();
    const bp = 0.1;
    swarm.step(DT, frame(bp), away, true);
    const pointer = { x: 0.5, y: 0.85, strength: 1, pressed: false };
    for (let i = 0; i < 30; i++) swarm.step(DT, frame(bp, i * DT), pointer, true);
    expect(swarm.active.length).toBeGreaterThan(3);
    expect(swarm.active.length).toBeLessThanOrEqual(MAX_ACTIVE);
    const px = pointer.x * ASPECT;
    const moves = swarm.active
      .filter((q) => q.kind < 2)
      .map((q) => {
        const rest = flatDot(q.kind, q.a, q.b, bp, 0, 0.5, swarm.balls);
        const before = Math.hypot(rest.x - px, rest.y - pointer.y);
        const now = Math.hypot(q.x - px, q.y - pointer.y);
        return before - now;
      });
    // The dots have moved toward the pointer (a few that just joined, or sit right at it, have
    // not), and not all by the same amount.
    expect(moves.filter((m) => m > 0.001).length).toBeGreaterThan(moves.length * 0.7);
    expect(Math.max(...moves) - Math.min(...moves)).toBeGreaterThan(0.002);
  });

  it("hands every dot back to the field once the pointer leaves", () => {
    const swarm = new Swarm();
    const pointer = { x: 0.5, y: 0.85, strength: 1, pressed: false };
    for (let i = 0; i < 30; i++) swarm.step(DT, frame(0.1, i * DT), pointer, true);
    expect(swarm.active.length).toBeGreaterThan(0);
    for (let i = 0; i < 400; i++) swarm.step(DT, frame(0.1, 1 + i * DT), away, true);
    expect(swarm.active).toHaveLength(0);
  });

  it("steals globe dots while dragging across a globe, and sends them home on release", () => {
    const swarm = new Swarm();
    const { bp, index } = untilGlobe(swarm);
    const ball = swarm.balls[index]!;
    const r = limbRadius(ball);
    let time = 100;
    const at = (i: number, pressed: boolean) => ({
      x: (ball.cx + Math.sin(i * 0.4) * r * 0.6) / ASPECT,
      y: ball.cy,
      strength: 1,
      pressed,
    });
    for (let i = 0; i < 40; i++) swarm.step(DT, frame(bp, (time += DT)), at(i, true), true);
    const stolen = swarm.active.filter((q) => q.mode === "captured");
    expect(stolen.length).toBeGreaterThan(10);
    expect(stolen.length).toBeLessThanOrEqual(MAX_CAPTURED);
    expect(stolen.every((q) => q.kind === 2 + index)).toBe(true);

    swarm.step(DT, frame(bp, (time += DT)), at(40, false), true);
    expect(swarm.active.some((q) => q.mode === "captured")).toBe(false);
    expect(swarm.active.filter((q) => q.mode === "return").length).toBe(stolen.length);
    // Pointer gone: everything settles home and is handed back.
    for (let i = 0; i < 600; i++) swarm.step(DT, frame(bp, (time += DT)), away, true);
    expect(swarm.active).toHaveLength(0);
  });

  it("does not steal from a ball that has not formed", () => {
    const swarm = new Swarm();
    swarm.step(DT, frame(0.1), away, true);
    const ball = swarm.balls[0]!;
    expect(ball.form).toBe(0);
    for (let i = 0; i < 60; i++) {
      const x = (ball.cx + Math.sin(i * 0.4) * 0.05) / ASPECT;
      swarm.step(DT, frame(0.1, i * DT), { x, y: ball.cy, strength: 1, pressed: true }, true);
    }
    expect(swarm.active.some((q) => q.mode === "captured")).toBe(false);
  });

  it("drops all simulation on a still frame", () => {
    const swarm = new Swarm();
    const pointer = { x: 0.5, y: 0.85, strength: 1, pressed: false };
    for (let i = 0; i < 10; i++) swarm.step(DT, frame(0.1, i * DT), pointer, true);
    swarm.step(DT, frame(0.1), pointer, false);
    expect(swarm.active).toHaveLength(0);
  });

  it("writes exactly its declared uniform block", () => {
    const swarm = new Swarm();
    const pointer = { x: 0.5, y: 0.85, strength: 1, pressed: false };
    for (let i = 0; i < 10; i++) swarm.step(DT, frame(3, i * DT), pointer, true);
    const u = new Float32Array(SWARM_FLOATS + 8).fill(-7);
    swarm.write(u, new Uint32Array(u.buffer), 4);
    expect(u.slice(0, 4).every((v) => v === -7)).toBe(true);
    expect(u.slice(4 + SWARM_FLOATS).every((v) => v === -7)).toBe(true);
    expect(u.slice(4, 4 + SWARM_FLOATS).every((v) => v !== -7)).toBe(true);
  });
});
