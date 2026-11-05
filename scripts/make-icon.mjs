// Generates the 1024x1024 source icon (src-tauri/app-icon.png) with no dependencies.
// Run `node scripts/make-icon.mjs && pnpm tauri icon src-tauri/app-icon.png` to refresh icons.
//
// The mark matches src/components/brand/Logo.tsx (64-unit grid): a luminous core, an open orbit
// ring, and a small spark in the gap. Keep the two in sync.
import { deflateSync } from "node:zlib";
import { writeFileSync } from "node:fs";

const SIZE = 1024;
const px = Buffer.alloc(SIZE * SIZE * 4);

const mix = (a, b, t) => a + (b - a) * t;
const clamp01 = (v) => Math.min(1, Math.max(0, v));

// Rounded-square tile (signed distance, negative inside).
const R = 230;
const half = SIZE / 2 - 24;
function tileDistance(x, y) {
  const qx = Math.abs(x - SIZE / 2) - (half - R);
  const qy = Math.abs(y - SIZE / 2) - (half - R);
  return Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - R;
}

// Mark geometry on the 64-unit grid, scaled to the canvas.
const U = 12.5;
const C = SIZE / 2;
const RING_R = 22 * U;
const RING_W = 3.6 * U;
const CORE_R = 8.6 * U;
const SPARK_R = 3.4 * U;
const GAP_FROM = (-62 * Math.PI) / 180; // gap sits at the upper right, 3 o'clock = 0
const GAP_TO = (-14 * Math.PI) / 180;
const MID = (GAP_FROM + GAP_TO) / 2;
const SPARK = { x: C + RING_R * Math.cos(MID), y: C + RING_R * Math.sin(MID) };

const dist2 = (x, y, p) => Math.hypot(x - p.x, y - p.y);
const ringPoint = (angle) => ({ x: C + RING_R * Math.cos(angle), y: C + RING_R * Math.sin(angle) });
const CAP_A = ringPoint(GAP_FROM);
const CAP_B = ringPoint(GAP_TO);

// Angle of a point as seen from the centre, unwrapped so the gap is one contiguous range.
function ringAngle(x, y) {
  const a = Math.atan2(y - C, x - C);
  return a > GAP_TO + Math.PI ? a - 2 * Math.PI : a;
}

// True where the orbit ring is inked: the stroke, minus the gap, plus its two round caps.
function onRing(x, y) {
  if (Math.abs(Math.hypot(x - C, y - C) - RING_R) > RING_W / 2) return false;
  const a = ringAngle(x, y);
  const inGap = a > GAP_FROM && a < GAP_TO;
  return !inGap || dist2(x, y, CAP_A) <= RING_W / 2 || dist2(x, y, CAP_B) <= RING_W / 2;
}

// Coverage of the mark (0 or 1) at a point, in canvas units; the caller supersamples.
function markCoverage(x, y) {
  const inCore = Math.hypot(x - C, y - C) <= CORE_R;
  const inSpark = dist2(x, y, SPARK) <= SPARK_R;
  return inCore || inSpark || onRing(x, y) ? 1 : 0;
}

const SS = 3; // 3x3 supersampling keeps the edges clean at every downscaled size

// Average tile and mark coverage over an SS x SS grid of sub-samples.
function samplePixel(x, y) {
  let tile = 0;
  let mark = 0;
  for (let n = 0; n < SS * SS; n++) {
    const fx = x + ((n % SS) + 0.5) / SS;
    const fy = y + (Math.floor(n / SS) + 0.5) / SS;
    if (tileDistance(fx, fy) <= 0) tile++;
    mark += markCoverage(fx, fy);
  }
  return { tile: tile / (SS * SS), mark: mark / (SS * SS) };
}

for (let y = 0; y < SIZE; y++) {
  for (let x = 0; x < SIZE; x++) {
    const { tile, mark } = samplePixel(x, y);
    if (tile <= 0) continue;

    // Deep charcoal tile with a faint vertical gradient and a soft centre glow.
    const v = y / SIZE;
    let r = mix(26, 13, v);
    let g = mix(28, 14, v);
    let b = mix(36, 19, v);
    const glow = Math.exp(-Math.pow(Math.hypot(x - C, y - C) / 420, 2)) * 0.16;
    r = mix(r, 90, glow);
    g = mix(g, 150, glow);
    b = mix(b, 230, glow);

    // Mark: teal to violet along the diagonal.
    const t = clamp01(((x - C) / 600 + (y - C) / 600) * 0.5 + 0.5);
    const mr = mix(80, 160, t);
    const mg = mix(215, 125, t);
    const mb = mix(215, 250, t);
    r = mix(r, mr, mark);
    g = mix(g, mg, mark);
    b = mix(b, mb, mark);

    const i = (y * SIZE + x) * 4;
    px[i] = Math.round(r);
    px[i + 1] = Math.round(g);
    px[i + 2] = Math.round(b);
    px[i + 3] = Math.round(tile * 255);
  }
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

const raw = Buffer.alloc((SIZE * 4 + 1) * SIZE);
for (let y = 0; y < SIZE; y++) {
  raw[y * (SIZE * 4 + 1)] = 0; // filter: none
  px.copy(raw, y * (SIZE * 4 + 1) + 1, y * SIZE * 4, (y + 1) * SIZE * 4);
}
const ihdr = Buffer.alloc(13);
ihdr.writeUInt32BE(SIZE, 0);
ihdr.writeUInt32BE(SIZE, 4);
ihdr[8] = 8; // bit depth
ihdr[9] = 6; // RGBA
const png = Buffer.concat([
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
  chunk("IHDR", ihdr),
  chunk("IDAT", deflateSync(raw, { level: 9 })),
  chunk("IEND", Buffer.alloc(0)),
]);
writeFileSync(new URL("../src-tauri/app-icon.png", import.meta.url), png);
console.log("wrote src-tauri/app-icon.png");
