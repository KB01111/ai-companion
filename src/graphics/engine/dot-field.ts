/**
 * Where every neon dot is, computed exactly as the shader computes it (shaders/aurora.wgsl.ts).
 *
 * The dots are procedural: the shader derives each one from an integer hash of its grid cell, so
 * there is no list of them anywhere. To let the pointer push and pull individual dots, the engine
 * needs to know where the dots near it are, so this mirrors the shader's dot formulas line for
 * line. The hash is integer-only (PCG) so both sides get bit-identical values; positions then
 * agree to float precision. Any change to the dot formulas must be made in both places.
 *
 * Coordinates are "screen units": x across 0..aspect, y down 0..1.
 */

/** Grid cells per screen height, and how many cells hold a dot, for the two pullable layers. */
export const LAYER_SCALE = [38, 16] as const;
export const LAYER_SHARE = [0.56, 0.4] as const;
/** Latitude bands of a globe, and dots around its equator. */
export const GLOBE_BANDS = 16;
export const GLOBE_EQUATOR = 34;
/** Bits reserved per globe in the hide mask (bands x equator dots). */
export const GLOBE_SLOTS = GLOBE_BANDS * GLOBE_EQUATOR;

/** The parts of a ball the dot formulas need. */
export interface WarpBall {
  cx: number;
  cy: number;
  form: number;
  swirl: number;
  rb: number;
  rcap: number;
  rout: number;
  globe: number;
  spin: number;
  tilt: number;
  /** Integer seed for this ball's globe dots (changes every cycle). */
  salt: number;
}

/** PCG hash, as in the shader. */
export function pcg(v: number): number {
  const state = (Math.imul(v >>> 0, 747796405) + 2891336453) >>> 0;
  const word = Math.imul(((state >>> ((state >>> 28) + 4)) ^ state) >>> 0, 277803737) >>> 0;
  return ((word >>> 22) ^ word) >>> 0;
}

/** A 0..1 hash of an integer cell and a salt, bit-identical to the shader's `ihash`. */
export function ihash(x: number, y: number, salt: number): number {
  const h = pcg((x >>> 0) ^ pcg(((y >>> 0) + (salt >>> 0)) >>> 0));
  return (h >>> 8) / 16777216;
}

const smoothstep = (a: number, b: number, x: number) => {
  const t = Math.min(1, Math.max(0, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};
const mix = (a: number, b: number, t: number) => a + (b - a) * t;

function formedRadius(r: number, b: WarpBall): number {
  if (r < b.rcap) {
    const x = r / b.rcap;
    return b.rb * mix(x, x * Math.sqrt(2 - x * x), 0.6);
  }
  return b.rb + ((r - b.rcap) * (b.rout - b.rb)) / (b.rout - b.rcap);
}

function screenRadius(r: number, b: WarpBall): number {
  if (r >= b.rout) return r;
  return mix(r, formedRadius(r, b), b.form);
}

function swirlAt(r: number, b: WarpBall): number {
  if (r < b.rcap) return b.swirl * (1.15 - (0.6 * r) / b.rcap);
  return b.swirl * 0.55 * Math.max(1 - (r - b.rcap) / (b.rout - b.rcap), 0);
}

/** Home point -> screen point under a ball's warp. */
export function warp(hx: number, hy: number, b: WarpBall): [number, number] {
  const vx = hx - b.cx;
  const vy = hy - b.cy;
  const r = Math.hypot(vx, vy);
  if (r >= b.rout || r < 1e-6 || Math.abs(b.form) < 1e-4) return [hx, hy];
  const a = swirlAt(r, b);
  const R = screenRadius(r, b) / r;
  const cs = Math.cos(a);
  const sn = Math.sin(a);
  return [b.cx + (vx * cs - vy * sn) * R, b.cy + (vx * sn + vy * cs) * R];
}

/** Screen point -> home point (the inverse of `warp`). */
export function unwarp(sx: number, sy: number, b: WarpBall): [number, number] {
  const vx = sx - b.cx;
  const vy = sy - b.cy;
  const rs = Math.hypot(vx, vy);
  if (rs >= b.rout || rs < 1e-6 || Math.abs(b.form) < 1e-4) return [sx, sy];
  let lo = 0;
  let hi = b.rout;
  for (let i = 0; i < 24; i++) {
    const mid = 0.5 * (lo + hi);
    if (screenRadius(mid, b) < rs) lo = mid;
    else hi = mid;
  }
  const r = 0.5 * (lo + hi);
  const a = -swirlAt(r, b);
  const cs = Math.cos(a);
  const sn = Math.sin(a);
  return [b.cx + ((vx * cs - vy * sn) * r) / rs, b.cy + ((vx * sn + vy * cs) * r) / rs];
}

/** The ball whose warp reaches furthest toward a point (supports never overlap). */
export function nearestBall<T extends WarpBall>(x: number, y: number, balls: readonly T[]): T {
  let best = balls[0]!;
  let q = Math.hypot(x - best.cx, y - best.cy) - best.rout;
  for (const b of balls) {
    const d = Math.hypot(x - b.cx, y - b.cy) - b.rout;
    if (d < q) {
      best = b;
      q = d;
    }
  }
  return best;
}

/** The drift of a layer's grid, in cells. */
export function layerDrift(layer: number, bp: number): [number, number] {
  return [layer * 3.7, bp * (0.35 + 0.25 * layer)];
}

export interface FlatDot {
  /** Home position, before any ball warp. */
  hx: number;
  hy: number;
  /** On-screen position. */
  x: number;
  y: number;
  /** 0..1: how visible the dot is (0 when its cell holds none). */
  present: number;
}

/** The dot of one cell of a flat layer (shader: flatHome and the presence part of flatLook). */
export function flatDot(
  layer: number,
  cx: number,
  cy: number,
  bp: number,
  align: number,
  density: number,
  balls: readonly WarpBall[],
): FlatDot {
  const salt = layer * 16;
  const h = ihash(cx, cy, salt);
  const h2 = ihash(cx, cy, salt + 1);
  const h3 = ihash(cx, cy, salt + 2);
  const scale = LAYER_SCALE[layer === 0 ? 0 : 1];
  const [dx, dy] = layerDrift(layer, bp);
  const wobble = Math.sin(bp * (1.1 + h2) + h * 6.2831) * 0.08;
  const ox = mix((h2 - 0.5) * 0.6 + wobble, 0, align);
  const oy = (h3 - 0.5) * 0.6;
  const hx = (cx + 0.5 + ox - dx) / scale;
  const hy = (cy + 0.5 + oy - dy) / scale;
  const ball = nearestBall(hx, hy, balls);
  const inBall =
    1 - smoothstep(ball.rcap * 0.8, ball.rcap * 1.05, Math.hypot(hx - ball.cx, hy - ball.cy));
  const e = Math.max(ball.form, 0) * inBall;
  const share = LAYER_SHARE[layer === 0 ? 0 : 1] * (0.45 + 0.55 * density);
  const shareHere = mix(share, 0.97, e);
  const present = smoothstep(1 - shareHere, 1 - shareHere + 0.06, h) * (1 - ball.globe * inBall);
  const [x, y] = warp(hx, hy, ball);
  return { hx, hy, x, y, present };
}

/** Longitude cells in a globe band. */
export function bandSize(jj: number): number {
  const latc = -Math.PI / 2 + ((jj + 0.5) * Math.PI) / GLOBE_BANDS;
  return Math.max(Math.round(GLOBE_EQUATOR * Math.cos(latc)), 1);
}

export interface GlobeDot {
  x: number;
  y: number;
  /** Depth toward the viewer, -1..1 (the far side is negative). */
  z: number;
  present: boolean;
}

/** One dot of a ball's globe, in view (shader: globeLook). */
export function globeDot(b: WarpBall, ii: number, jj: number): GlobeDot {
  const band = Math.PI / GLOBE_BANDS;
  const latc = -Math.PI / 2 + (jj + 0.5) * band;
  const n = bandSize(jj);
  const cellLon = (2 * Math.PI) / n;
  const salt = 1000 + b.salt * 4;
  const h = ihash(ii, jj, salt);
  const h2 = ihash(ii, jj, salt + 1);
  const h3 = ihash(ii, jj, salt + 2);
  const dLat = latc + (h2 - 0.5) * 0.55 * band;
  const dLon = -Math.PI + (ii + 0.5 + (h3 - 0.5) * 0.55) * cellLon;
  const cl = Math.cos(dLat);
  // Globe-local point, spun about the axis, then the axis tilted toward the viewer.
  const px = Math.sin(dLon) * cl;
  const py = Math.sin(dLat);
  const pz = Math.cos(dLon) * cl;
  const cs = Math.cos(b.spin);
  const sn = Math.sin(b.spin);
  const qx = px * cs + pz * sn;
  const qz0 = -px * sn + pz * cs;
  const ct = Math.cos(b.tilt);
  const st = Math.sin(b.tilt);
  const qy = py * ct - qz0 * st;
  const qz = py * st + qz0 * ct;
  const rs = Math.max(mix(b.rcap, b.rb, b.form), 1e-3);
  return { x: b.cx + qx * rs, y: b.cy - qy * rs, z: qz, present: h >= 0.12 };
}
