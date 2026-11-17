/**
 * The choreography of the neon dot swarm: where the glowing balls form, how far each has formed,
 * how it spins, and the individual dots the pointer is pushing and pulling.
 *
 * The dots themselves are procedural in the shader. This decides the few values that move them,
 * once per frame on the CPU. It also runs real physics for the dots nearest the pointer: those are
 * found with the shader's own formulas (dot-field.ts), simulated as springs with their own
 * stiffness and pull, hidden from the procedural field through a bit mask, and drawn by the shader
 * at their simulated positions with the same look, so they detach and settle back seamlessly.
 *
 *   hover     dots near the pointer are drawn toward it, each at its own pace, and spring home
 *   drag      dragging across a formed globe tears dots off it; they swarm around the pointer
 *   release   the stolen dots fly back to their place on the still-spinning globe
 *
 * Pure and clock-free: callers pass the time, the dot phase and the pointer, so it is unit-tested
 * without a GPU. Coordinates are "screen units": x across 0..aspect, y down 0..1.
 */

import {
  bandSize,
  flatDot,
  GLOBE_BANDS,
  GLOBE_SLOTS,
  GLOBE_EQUATOR,
  globeDot,
  LAYER_SCALE,
  layerDrift,
  nearestBall,
  unwarp,
  type WarpBall,
} from "./dot-field";

export const BALLS = 3;
/** Dots simulated at once, and how many of them can be stolen. */
export const MAX_ACTIVE = 72;
export const MAX_CAPTURED = 40;

/** Hide-mask windows (in cells) around the pointer for the two flat layers. */
export const WINDOW = [28, 14] as const;
/** First bit of each mask region: layer 0, layer 1, then one globe per ball. */
export const MASK_LAYER1 = 800;
export const MASK_GLOBES = 1024;
export const MASK_WORDS = 84;

/** Floats per ball and per simulated dot (whole vec4s in the shader). */
export const BALL_FLOATS = 16;
export const ACTIVE_FLOATS = 12;
/**
 * Floats written in total: header (8), balls, the hide mask (as u32 words) and the active dots.
 */
export const SWARM_FLOATS = 8 + BALLS * BALL_FLOATS + MASK_WORDS + MAX_ACTIVE * ACTIVE_FLOATS;

export interface SwarmPointer {
  /** 0..1 across the window, y down. */
  x: number;
  y: number;
  /** 0..1: how present the pointer is (eased in and out by the engine). */
  strength: number;
  /** True while the primary button is held. */
  pressed: boolean;
}

export interface SwarmFrame {
  /** Dot phase: drives drift and the ball cycles; frozen under reduced motion. */
  bp: number;
  /** Wall-clock seconds. */
  time: number;
  aspect: number;
  /** 0..1 dot density for the agent state. */
  density: number;
  /** 0..1 pull of the dots onto column lines (compute effect). */
  align: number;
}

export interface BallState extends WarpBall {
  /** Palette position of the ball's colour. */
  hue: number;
  /** Burst shock ring: radius and brightness. */
  shockR: number;
  shockI: number;
}

type Mode = "hover" | "captured" | "return";

interface Particle {
  /** 0, 1: flat layer; 2 + k: globe of ball k. */
  kind: number;
  /** Cell (flat) or longitude/band (globe). */
  a: number;
  b: number;
  /** Globe dots belong to one cycle of their ball. */
  salt: number;
  mode: Mode;
  x: number;
  y: number;
  vx: number;
  vy: number;
  /** Stiffness and pull, different for every dot so they react individually. */
  k: number;
  pull: number;
  /** Orbit around the pointer while stolen. */
  orbitR: number;
  orbitW: number;
  orbitA: number;
  /** Fades out when its dot no longer exists (its ball burst while it was away). */
  alpha: number;
  excite: number;
}

/** Cycle length per ball, in dot-phase units (about 20 s at the idle speed). */
const PERIOD = 7;
const BURST_AT = 0.78;
/** Pointer influence radius, at rest and while pressed. */
const REACH = 0.11;
const REACH_PRESSED = 0.14;
/** How far the magnet draws a dot right next to it, in screen units, before its own pull. */
const PULL = 0.04;
/** Physics substep. */
const STEP = 1 / 240;

const fract = (x: number) => x - Math.floor(x);
const hash = (n: number) => fract(Math.sin(n * 12.9898 + 78.233) * 43758.5453);
const smoothstep = (a: number, b: number, x: number) => {
  const t = Math.min(1, Math.max(0, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};
const mix = (a: number, b: number, t: number) => a + (b - a) * t;
const put4 = (u: Float32Array, o: number, a: number, b: number, c: number, d: number) => {
  u[o] = a;
  u[o + 1] = b;
  u[o + 2] = c;
  u[o + 3] = d;
};

/** Formation over one cycle: drift, gather, hold, burst past zero, relax. */
export function formation(ph: number): number {
  if (ph < BURST_AT) {
    const t = smoothstep(0.05, 0.23, ph);
    // Smootherstep: the last dots settle in gently.
    return t * t * (3 - 2 * t);
  }
  const k = (ph - BURST_AT) / (1 - BURST_AT);
  const gone = smoothstep(0, 0.14, k);
  return 1 - gone - 0.35 * gone * (1 - smoothstep(0.14, 1, k));
}

/** The radius of a ball's limb for its current formation (what the globe is drawn at). */
export function limbRadius(b: BallState): number {
  return mix(b.rcap, b.rb, b.form);
}

export class Swarm {
  readonly balls: BallState[] = Array.from({ length: BALLS }, () => ({
    cx: 0,
    cy: 0,
    form: 0,
    swirl: 0,
    rb: 0.1,
    rcap: 0.15,
    rout: 0.2,
    hue: 0,
    shockR: 0,
    shockI: 0,
    globe: 0,
    spin: 0,
    tilt: 0,
    salt: 0,
  }));
  private particles: Particle[] = [];
  private readonly byKey = new Map<string, Particle>();
  private readonly mask = new Uint32Array(MASK_WORDS);
  /** Window origins (cell ids) of the flat layers' hide masks. */
  readonly windowOrigin: [number, number][] = [
    [0, 0],
    [0, 0],
  ];
  private windowSet = false;
  private captureDebt = 0;
  private wasPressed = false;
  private last = { x: 0, y: 0, valid: false };
  private seed = 0;
  /** Pointer velocity in screen units per second, smoothed. */
  readonly velocity = { x: 0, y: 0 };
  private bounds = { x: 0, y: 0, r: 0 };

  get active(): readonly Readonly<Particle>[] {
    return this.particles;
  }

  get captured(): number {
    return this.particles.filter((p) => p.mode === "captured").length;
  }

  step(dt: number, f: SwarmFrame, p: SwarmPointer, moving: boolean): void {
    this.layout(f.bp, f.aspect);
    if (!moving) {
      // Still frames take no input and show every dot at rest.
      this.particles = [];
      this.byKey.clear();
      this.velocity.x = 0;
      this.velocity.y = 0;
      this.last.valid = false;
      this.wasPressed = false;
      this.buildMask();
      return;
    }

    const px = p.x * f.aspect;
    const py = p.y;
    if (this.last.valid && dt > 0) {
      const k = 1 - Math.exp(-dt * 14);
      this.velocity.x += ((px - this.last.x) / dt - this.velocity.x) * k;
      this.velocity.y += ((py - this.last.y) / dt - this.velocity.y) * k;
    }
    this.last.x = px;
    this.last.y = py;
    this.last.valid = true;
    const present = p.strength > 0.05;
    const pressed = p.pressed && present;
    const speed = Math.hypot(this.velocity.x, this.velocity.y);

    // A formed ball near the pointer leans toward it.
    for (const b of this.balls) {
      const r = limbRadius(b);
      const d = Math.hypot(px - b.cx, py - b.cy);
      const near = Math.exp(-((d / (r * 2.4)) ** 2)) * Math.max(b.form, 0) * p.strength;
      if (near > 0.001) {
        const lean = Math.min(0.12 * near, 0.03 / Math.max(d, 1e-3));
        b.cx += (px - b.cx) * lean;
        b.cy += (py - b.cy) * lean;
      }
    }

    this.placeWindows(px, py, f.bp);
    if (present) this.gather(px, py, f, pressed ? REACH_PRESSED : REACH);

    // Dragging across a formed globe tears dots off it, more the faster it moves.
    const ball = nearestBall(px, py, this.balls);
    const overGlobe =
      pressed &&
      ball.globe > 0.5 &&
      Math.hypot(px - ball.cx, py - ball.cy) < limbRadius(ball) + 0.05;
    if (overGlobe) {
      this.captureDebt = Math.min(this.captureDebt + dt * (12 + Math.min(speed, 2.5) * 45), 6);
      while (this.captureDebt >= 1 && this.captured < MAX_CAPTURED) {
        this.captureDebt -= 1;
        if (!this.capture(ball, px, py)) break;
      }
    } else {
      this.captureDebt = 0;
    }

    // Letting go sends every stolen dot home.
    if (this.wasPressed && !pressed) {
      for (const q of this.particles) if (q.mode === "captured") q.mode = "return";
    }
    this.wasPressed = pressed;

    this.simulate(dt, f, px, py, p.strength, pressed);
    this.buildMask();
  }

  /** Each ball owns a third of the window and its own cycle; it moves only while scattered. */
  private layout(bp: number, aspect: number) {
    const w = aspect / BALLS;
    for (const [k, b] of this.balls.entries()) {
      const period = PERIOD + k * 1.0;
      const t = bp / period + k * 0.41;
      const cycle = Math.floor(t);
      const ph = t - cycle;
      const seed = cycle * 1.37 + k * 11;
      b.salt = ((cycle * 3 + k) & 0xffff) >>> 0;
      b.rout = Math.min(0.23, w * 0.42);
      b.rcap = b.rout * 0.7;
      b.rb = b.rout * mix(0.42, 0.54, hash(seed + 3));
      const slack = Math.max(w - 2 * (b.rout + 0.03), 0);
      const top = b.rout + 0.03;
      b.cx = (k + 0.5) * w + (hash(seed + 1) - 0.5) * slack;
      b.cy = mix(top, Math.max(0.72 - b.rout, top), hash(seed + 2));
      b.form = formation(ph);
      const dir = hash(seed + 4) < 0.5 ? -1 : 1;
      b.swirl = b.form * 1.6 * ph * dir;
      b.hue = hash(seed + 5);
      const bk = Math.min(1, Math.max(0, (ph - BURST_AT) / (1 - BURST_AT)));
      b.shockR = mix(b.rb, b.rout * 0.97, Math.sqrt(bk));
      b.shockI = smoothstep(0, 0.03, bk) * (1 - bk) * (1 - bk);
      b.globe = ph < BURST_AT ? smoothstep(0.55, 0.95, b.form) : 1 - smoothstep(0, 0.05, bk);
      b.spin = dir * ph * period * 1.8 + hash(seed + 6) * 6.283;
      b.tilt = 0.2 + 0.35 * hash(seed + 7);
    }
  }

  /** Keep the hide-mask windows around the pointer, moving them only when it nears an edge. */
  private placeWindows(px: number, py: number, bp: number) {
    const [hx, hy] = unwarp(px, py, nearestBall(px, py, this.balls));
    for (let layer = 0; layer < 2; layer++) {
      const size = WINDOW[layer === 0 ? 0 : 1];
      const margin = Math.floor(size * 0.3);
      const [dx, dy] = layerDrift(layer, bp);
      const scale = LAYER_SCALE[layer === 0 ? 0 : 1];
      const cx = Math.floor(hx * scale + dx);
      const cy = Math.floor(hy * scale + dy);
      const o = this.windowOrigin[layer]!;
      const inside =
        cx - o[0] >= margin &&
        cx - o[0] < size - margin &&
        cy - o[1] >= margin &&
        cy - o[1] < size - margin;
      if (!this.windowSet || !inside) {
        o[0] = cx - Math.floor(size / 2);
        o[1] = cy - Math.floor(size / 2);
        // A dot outside the new window could no longer be hidden: let it go where it is.
        for (const q of [...this.particles]) {
          const inWindow =
            q.a - o[0] >= 0 && q.a - o[0] < size && q.b - o[1] >= 0 && q.b - o[1] < size;
          if (q.kind === layer && !inWindow) this.remove(q);
        }
      }
    }
    this.windowSet = true;
  }

  /** Start simulating the visible dots within reach of the pointer, nearest first. */
  private gather(px: number, py: number, f: SwarmFrame, reach: number) {
    const found: {
      kind: number;
      a: number;
      b: number;
      salt: number;
      x: number;
      y: number;
      d: number;
    }[] = [];
    const [hx, hy] = unwarp(px, py, nearestBall(px, py, this.balls));
    for (let layer = 0; layer < 2; layer++) {
      const size = WINDOW[layer === 0 ? 0 : 1];
      const o = this.windowOrigin[layer]!;
      const scale = LAYER_SCALE[layer === 0 ? 0 : 1];
      const [dx, dy] = layerDrift(layer, f.bp);
      // Search the home cells around the pointer; a ball can spread home points up to about
      // 1.5 times their on-screen distance.
      const span = Math.ceil(reach * scale * 1.5) + 1;
      const gx = Math.floor(hx * scale + dx);
      const gy = Math.floor(hy * scale + dy);
      const y0 = Math.max(o[1], gy - span);
      const y1 = Math.min(o[1] + size - 1, gy + span);
      const x0 = Math.max(o[0], gx - span);
      const x1 = Math.min(o[0] + size - 1, gx + span);
      for (let cy = y0; cy <= y1; cy++) {
        for (let cx = x0; cx <= x1; cx++) {
          const dot = flatDot(layer, cx, cy, f.bp, f.align, f.density, this.balls);
          if (dot.present < 0.3) continue;
          const d = Math.hypot(dot.x - px, dot.y - py);
          if (d < reach) found.push({ kind: layer, a: cx, b: cy, salt: 0, x: dot.x, y: dot.y, d });
        }
      }
    }
    for (const [k, ball] of this.balls.entries()) {
      if (ball.globe < 0.05) continue;
      if (Math.hypot(px - ball.cx, py - ball.cy) > limbRadius(ball) + reach) continue;
      for (let jj = 0; jj < GLOBE_BANDS; jj++) {
        const n = bandSize(jj);
        for (let ii = 0; ii < n; ii++) {
          const dot = globeDot(ball, ii, jj);
          if (!dot.present || dot.z < -0.2) continue;
          const d = Math.hypot(dot.x - px, dot.y - py);
          if (d < reach)
            found.push({ kind: 2 + k, a: ii, b: jj, salt: ball.salt, x: dot.x, y: dot.y, d });
        }
      }
    }
    found.sort((l, r) => l.d - r.d);
    for (const c of found) {
      if (this.particles.length >= MAX_ACTIVE) break;
      if (this.byKey.has(keyOf(c))) continue;
      this.spawn(c.kind, c.a, c.b, c.salt, c.x, c.y);
    }
  }

  private spawn(kind: number, a: number, b: number, salt: number, x: number, y: number): Particle {
    const s = hash(++this.seed * 7.13 + a * 0.37 + b * 0.71);
    const s2 = hash(s * 91.7);
    const q: Particle = {
      kind,
      a,
      b,
      salt,
      mode: "hover",
      x,
      y,
      vx: 0,
      vy: 0,
      k: mix(45, 110, s),
      pull: mix(0.45, 1.6, s2),
      orbitR: mix(0.016, 0.055, hash(s * 13.1)),
      orbitW: mix(2.2, 5.0, hash(s * 5.3)) * (hash(s * 3.9) < 0.5 ? -1 : 1),
      orbitA: s2 * 6.283,
      alpha: 1,
      excite: 0,
    };
    this.particles.push(q);
    this.byKey.set(keyOf(q), q);
    return q;
  }

  /** Tear the globe dot nearest the pointer off a ball. */
  private capture(ball: BallState, px: number, py: number): boolean {
    const k = this.balls.indexOf(ball);
    let best: { ii: number; jj: number; x: number; y: number } | null = null;
    let bestD = Infinity;
    for (let jj = 0; jj < GLOBE_BANDS; jj++) {
      const n = bandSize(jj);
      for (let ii = 0; ii < n; ii++) {
        const existing = this.byKey.get(`${2 + k}:${ii}:${jj}:${ball.salt}`);
        if (existing && existing.mode === "captured") continue;
        const dot = globeDot(ball, ii, jj);
        if (!dot.present || dot.z < -0.1) continue;
        const d = Math.hypot(dot.x - px, dot.y - py);
        if (d < bestD) {
          bestD = d;
          best = { ii, jj, x: dot.x, y: dot.y };
        }
      }
    }
    if (!best) return false;
    let q = this.byKey.get(`${2 + k}:${best.ii}:${best.jj}:${ball.salt}`);
    if (!q) {
      if (this.particles.length >= MAX_ACTIVE) {
        // Make room: the calmest hovering flat dot snaps home.
        const calm = this.particles.find((c) => c.mode === "hover" && c.kind < 2);
        if (!calm) return false;
        this.remove(calm);
      }
      q = this.spawn(2 + k, best.ii, best.jj, ball.salt, best.x, best.y);
    }
    q.mode = "captured";
    // A kick away from the globe as it tears free.
    const ox = q.x - ball.cx;
    const oy = q.y - ball.cy;
    const ol = Math.max(Math.hypot(ox, oy), 1e-4);
    q.vx += (ox / ol) * 0.6;
    q.vy += (oy / ol) * 0.6;
    q.excite = 2.5;
    return true;
  }

  private remove(q: Particle) {
    this.byKey.delete(keyOf(q));
    const i = this.particles.indexOf(q);
    if (i >= 0) this.particles.splice(i, 1);
  }

  /** Where a simulated dot belongs right now, or null if its dot has gone. */
  private rest(q: Particle, f: SwarmFrame): [number, number] | null {
    if (q.kind < 2) {
      const dot = flatDot(q.kind, q.a, q.b, f.bp, f.align, f.density, this.balls);
      return dot.present > 0.02 ? [dot.x, dot.y] : null;
    }
    const ball = this.balls[q.kind - 2];
    if (!ball || ball.salt !== q.salt || ball.globe < 0.05) return null;
    const dot = globeDot(ball, q.a, q.b);
    return [dot.x, dot.y];
  }

  private simulate(
    dt: number,
    f: SwarmFrame,
    px: number,
    py: number,
    strength: number,
    pressed: boolean,
  ) {
    const reach = pressed ? REACH_PRESSED : REACH;
    const steps = Math.min(16, Math.max(1, Math.ceil(dt / STEP)));
    const h = dt / steps;
    for (const q of [...this.particles]) {
      const home = this.rest(q, f);
      if (!home) {
        // Its dot no longer exists (the ball burst): fade out where it is.
        q.alpha -= dt * 2.5;
        if (q.alpha <= 0) {
          this.remove(q);
          continue;
        }
      }
      const [rx, ry] = home ?? [q.x, q.y];
      q.orbitA += q.orbitW * dt;
      for (let i = 0; i < steps; i++) {
        let ax: number;
        let ay: number;
        if (q.mode === "captured") {
          // Swarm around the pointer on its own orbit; stiffness differences string them out
          // into a comet tail behind a moving pointer.
          const tx = px + Math.cos(q.orbitA) * q.orbitR;
          const ty = py + Math.sin(q.orbitA) * q.orbitR * 0.7;
          const kc = q.k * 1.2;
          ax = kc * (tx - q.x) - 2 * 0.32 * Math.sqrt(kc) * q.vx;
          ay = kc * (ty - q.y) - 2 * 0.32 * Math.sqrt(kc) * q.vy;
        } else {
          // Spring toward home, or toward the spot the magnet draws it to: brisk and a little
          // bouncy when hovering, softer when flying back to a globe. The magnet's reach is
          // measured from the dot's home, so a dot leans toward the pointer by a bounded amount
          // (its own share, never past the pointer) instead of running away onto it.
          const k = q.mode === "return" ? q.k * 0.35 : q.k;
          const zeta = q.mode === "return" ? 0.55 : 0.26;
          let tx = rx;
          let ty = ry;
          if (q.mode === "hover" && strength > 0) {
            const dx = px - rx;
            const dy = py - ry;
            const d = Math.hypot(dx, dy);
            if (d < reach && d > 1e-5) {
              const w = (1 - (d / reach) ** 2) ** 2;
              const reachOut = PULL * (pressed ? 1.5 : 1) * strength * q.pull * w;
              const shift = Math.min(reachOut, Math.max(d - 0.012, 0) * 0.8);
              tx += (dx / d) * shift;
              ty += (dy / d) * shift;
            }
          }
          ax = k * (tx - q.x) - 2 * zeta * Math.sqrt(k) * q.vx;
          ay = k * (ty - q.y) - 2 * zeta * Math.sqrt(k) * q.vy;
        }
        q.vx += ax * h;
        q.vy += ay * h;
        q.x += q.vx * h;
        q.y += q.vy * h;
      }
      const sp = Math.hypot(q.vx, q.vy);
      q.excite = Math.max(q.excite - dt * 4, 0, Math.min(sp * 7, 2.2));
      if (q.mode === "captured") q.excite = Math.max(q.excite, 0.9);

      // Back at rest and out of the pointer's reach: hand the dot back to the procedural field.
      if (home && q.mode !== "captured") {
        const off = Math.hypot(q.x - rx, q.y - ry);
        const far = Math.hypot(px - rx, py - ry) > reach * 1.05 || strength < 0.05;
        if (off < 0.0012 && sp < 0.02 && (far || q.mode === "return")) this.remove(q);
      }
    }
    if (this.particles.length > 0) {
      let sx = 0;
      let sy = 0;
      for (const q of this.particles) {
        sx += q.x;
        sy += q.y;
      }
      sx /= this.particles.length;
      sy /= this.particles.length;
      let r = 0;
      for (const q of this.particles) {
        r = Math.max(r, Math.hypot(q.x - sx, q.y - sy) + Math.hypot(q.vx, q.vy) * 0.05);
      }
      this.bounds = { x: sx, y: sy, r: r + 0.045 };
    }
  }

  private buildMask() {
    this.mask.fill(0);
    for (const q of this.particles) {
      let bit: number;
      if (q.kind < 2) {
        const size = WINDOW[q.kind === 0 ? 0 : 1];
        const o = this.windowOrigin[q.kind]!;
        const lx = q.a - o[0];
        const ly = q.b - o[1];
        if (lx < 0 || ly < 0 || lx >= size || ly >= size) continue;
        bit = (q.kind === 0 ? 0 : MASK_LAYER1) + ly * size + lx;
      } else {
        const ball = this.balls[q.kind - 2];
        if (!ball || ball.salt !== q.salt) continue;
        bit = MASK_GLOBES + (q.kind - 2) * GLOBE_SLOTS + q.b * GLOBE_EQUATOR + q.a;
      }
      this.mask[bit >>> 5]! |= 1 << (bit & 31);
    }
  }

  /** Write the shader's swarm uniforms (SWARM_FLOATS slots) at `offset`. */
  write(u: Float32Array, bits: Uint32Array, offset: number): void {
    let o = offset;
    put4(u, o, this.particles.length, this.bounds.x, this.bounds.y, this.bounds.r);
    put4(
      u,
      o + 4,
      this.windowOrigin[0]![0],
      this.windowOrigin[0]![1],
      this.windowOrigin[1]![0],
      this.windowOrigin[1]![1],
    );
    o += 8;
    for (const b of this.balls) {
      put4(u, o, b.cx, b.cy, b.form, b.swirl);
      put4(u, o + 4, b.rb, b.rcap, b.rout, b.hue);
      put4(u, o + 8, b.shockR, b.shockI, b.globe, b.spin);
      put4(u, o + 12, b.tilt, b.salt, 0, 0);
      o += BALL_FLOATS;
    }
    bits.set(this.mask, o);
    o += MASK_WORDS;
    for (let i = 0; i < MAX_ACTIVE; i++) {
      const q = this.particles[i];
      if (q) {
        // The previous position is extrapolated from the velocity, for a motion streak.
        put4(u, o, q.x, q.y, q.x - q.vx * 0.04, q.y - q.vy * 0.04);
        const captured = q.mode === "captured" ? 1 : 0;
        put4(u, o + 4, q.kind + captured * 8, q.a, q.b, q.excite);
        put4(u, o + 8, Math.max(q.alpha, 0), 0, 0, 0);
      } else {
        u.fill(0, o, o + ACTIVE_FLOATS);
      }
      o += ACTIVE_FLOATS;
    }
  }
}

function keyOf(q: { kind: number; a: number; b: number; salt: number }): string {
  return `${q.kind}:${q.a}:${q.b}:${q.salt}`;
}
