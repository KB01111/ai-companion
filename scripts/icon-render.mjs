// Dependency-free raster renderer for the Helios mark, plus PNG and ICO encoders.
// The geometry and colours come from src/components/brand/mark-geometry.mjs, the same module the
// React <Logo> and the favicon use, so a raster icon always matches the in-app mark.
import { deflateSync } from "node:zlib";

import {
  BRAND,
  CENTER,
  MARK,
  TILE,
  gradientAt,
  hexToRgb,
  sparkCenter,
} from "../src/components/brand/mark-geometry.mjs";

const mix = (a, b, t) => a + (b - a) * t;
const mixRgb = (a, b, t) => [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)];

/** Share of the canvas radius an unplated mark (tray, MSIX) may fill. */
const UNPLATED_FILL = 0.47;

/** True when (gx, gy) lies inside the stroked arc, round caps included. */
function inArc(arc, gx, gy) {
  const dx = gx - CENTER;
  const dy = gy - CENTER;
  const half = arc.width / 2;
  const d = Math.hypot(dx, dy);
  if (Math.abs(d - arc.r) > half) return false; // sweep and caps both lie within half of the ring
  let a = (Math.atan2(dy, dx) * 180) / Math.PI - arc.from;
  a = ((a % 360) + 360) % 360;
  if (a <= arc.to - arc.from) return Math.abs(d - arc.r) <= half;
  // Outside the swept range: only the two round caps can be inked.
  for (const end of [arc.from, arc.to]) {
    const rad = (end * Math.PI) / 180;
    const ex = CENTER + arc.r * Math.cos(rad);
    const ey = CENTER + arc.r * Math.sin(rad);
    if (Math.hypot(gx - ex, gy - ey) <= half) return true;
  }
  return false;
}

function inSpark(spark, gx, gy) {
  const c = sparkCenter(spark);
  const x = Math.abs(gx - c.x);
  const y = Math.abs(gy - c.y);
  return x ** (2 / 3) + y ** (2 / 3) <= spark.r ** (2 / 3);
}

/** Whether the mark inks the grid position (0 or 1). */
function markCoverage(shape, gx, gy) {
  if (Math.hypot(gx - CENTER, gy - CENTER) <= shape.core.r) return 1;
  if (shape.spark && inSpark(shape.spark, gx, gy)) return 1;
  for (const arc of shape.arcs) if (inArc(arc, gx, gy)) return 1;
  return 0;
}

function markColor(shape, gx, gy) {
  let rgb = gradientAt(gx, gy);
  const d = Math.hypot(gx - CENTER, gy - CENTER);
  if (shape.core.hot && d <= shape.core.r) {
    rgb = mixRgb(rgb, hexToRgb(BRAND.hot), shape.core.hot * (1 - d / shape.core.r) ** 1.3);
  }
  return rgb;
}

/**
 * Render the mark to straight-alpha RGBA.
 * `plated` draws it on the dark rounded tile (app icon); otherwise it stands alone on transparent
 * (tray icon, MSIX assets). `variant` picks the full or the small, heavier mark.
 */
export function renderIcon({ size, variant = "full", plated = true }) {
  const shape = MARK[variant];
  const margin = plated ? TILE.margin[variant] : 0;
  const side = size * (1 - 2 * margin);
  const half = side / 2;
  const radius = side * TILE.radius;
  const k = plated
    ? (TILE.fill[variant] * side) / shape.extent
    : (UNPLATED_FILL * size) / shape.extent;
  const cx = size / 2;
  const ss = size >= 512 ? 3 : size >= 128 ? 4 : 6;
  const samples = ss * ss;
  const out = Buffer.alloc(size * size * 4);
  const top = hexToRgb(BRAND.tileTop);
  const bottom = hexToRgb(BRAND.tileBottom);
  const teal = hexToRgb(BRAND.teal);
  const orchid = hexToRgb(BRAND.orchid);

  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      let tile = 0;
      let mark = 0;
      for (let n = 0; n < samples; n++) {
        const sx = x + ((n % ss) + 0.5) / ss;
        const sy = y + (Math.floor(n / ss) + 0.5) / ss;
        if (plated) {
          const qx = Math.abs(sx - cx) - (half - radius);
          const qy = Math.abs(sy - cx) - (half - radius);
          const sd =
            Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - radius;
          if (sd <= 0) tile++;
        }
        mark += markCoverage(shape, CENTER + (sx - cx) / k, CENTER + (sy - cx) / k);
      }
      tile /= samples;
      mark /= samples;
      const alpha = plated ? tile : mark;
      if (alpha <= 0) continue;

      const gx = CENTER + (x + 0.5 - cx) / k;
      const gy = CENTER + (y + 0.5 - cx) / k;
      const ink = markColor(shape, gx, gy);
      let rgb = ink;
      if (plated) {
        // Charcoal tile with a faint vertical gradient and two soft palette glows.
        const u = (x + 0.5) / size;
        const v = (y + 0.5) / size;
        rgb = mixRgb(top, bottom, v);
        const g1 = Math.exp(-(((u - 0.28) ** 2 + (v - 0.22) ** 2) / 0.09)) * 0.2;
        const g2 = Math.exp(-(((u - 0.78) ** 2 + (v - 0.82) ** 2) / 0.09)) * 0.17;
        rgb = mixRgb(rgb, teal, g1);
        rgb = mixRgb(rgb, orchid, g2);
        rgb = mixRgb(rgb, ink, mark);
      }
      const i = (y * size + x) * 4;
      out[i] = Math.round(rgb[0]);
      out[i + 1] = Math.round(rgb[1]);
      out[i + 2] = Math.round(rgb[2]);
      out[i + 3] = Math.round(alpha * 255);
    }
  }
  return out;
}

// --- minimal PNG encoder ---
const crcTable = new Uint32Array(256).map((_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc32 = (buf) => {
  let c = 0xffffffff;
  for (const byte of buf) c = crcTable[(c ^ byte) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const chunk = (type, data) => {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
};

export function encodePng(size, rgba) {
  const stride = size * 4 + 1;
  const raw = Buffer.alloc(stride * size);
  for (let y = 0; y < size; y++) {
    raw[y * stride] = 0; // filter: none
    rgba.copy(raw, y * stride + 1, y * size * 4, (y + 1) * size * 4);
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

/** Render straight to PNG bytes. */
export const renderPng = (options) => encodePng(options.size, renderIcon(options));

/** ICO container with PNG frames (Vista and later): `[{ size, png }]`. */
export function encodeIco(frames) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2); // type: icon
  header.writeUInt16LE(frames.length, 4);
  let offset = 6 + 16 * frames.length;
  const entries = frames.map(({ size, png }) => {
    const e = Buffer.alloc(16);
    e[0] = size >= 256 ? 0 : size;
    e[1] = size >= 256 ? 0 : size;
    e.writeUInt16LE(1, 4); // colour planes
    e.writeUInt16LE(32, 6); // bits per pixel
    e.writeUInt32LE(png.length, 8);
    e.writeUInt32LE(offset, 12);
    offset += png.length;
    return e;
  });
  return Buffer.concat([header, ...entries, ...frames.map((f) => f.png)]);
}
