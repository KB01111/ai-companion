// Generates the 1024x1024 source icon (src-tauri/app-icon.png) with no dependencies.
// Run `node scripts/make-icon.mjs && pnpm tauri icon src-tauri/app-icon.png` to refresh icons.
import { deflateSync } from "node:zlib";
import { writeFileSync } from "node:fs";

const SIZE = 1024;
const px = Buffer.alloc(SIZE * SIZE * 4);

const mix = (a, b, t) => a + (b - a) * t;
const clamp01 = (v) => Math.min(1, Math.max(0, v));
const smooth = (e0, e1, x) => {
  const t = clamp01((x - e0) / (e1 - e0));
  return t * t * (3 - 2 * t);
};

// Rounded-square signed distance (for the tile) and a soft orb with an aurora tint.
const R = 230;
const half = SIZE / 2 - 24;
function tileAlpha(x, y) {
  const qx = Math.abs(x - SIZE / 2) - (half - R);
  const qy = Math.abs(y - SIZE / 2) - (half - R);
  const d = Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - R;
  return 1 - smooth(-1.5, 1.5, d);
}

for (let y = 0; y < SIZE; y++) {
  for (let x = 0; x < SIZE; x++) {
    const i = (y * SIZE + x) * 4;
    const a = tileAlpha(x, y);
    if (a <= 0) continue;

    // Charcoal tile with a faint vertical gradient.
    const v = y / SIZE;
    let r = mix(30, 14, v);
    let g = mix(32, 15, v);
    let b = mix(38, 19, v);

    // Orb: radial falloff from an off-centre light source.
    const cx = SIZE / 2;
    const cy = SIZE / 2 + 10;
    const dx = x - cx;
    const dy = y - cy;
    const dist = Math.hypot(dx, dy);
    const orb = 1 - smooth(250, 262, dist);
    if (orb > 0) {
      const lx = (x - (cx - 90)) / 380;
      const ly = (y - (cy - 110)) / 380;
      const light = clamp01(1 - Math.hypot(lx, ly));
      const t = clamp01((dx / 520 + 0.5) * 0.7 + (dy / 520 + 0.5) * 0.3);
      // teal -> violet aurora across the orb
      const orbR = mix(70, 150, t) + light * 90;
      const orbG = mix(200, 110, t) + light * 70;
      const orbB = mix(210, 245, t) + light * 40;
      r = mix(r, Math.min(255, orbR), orb);
      g = mix(g, Math.min(255, orbG), orb);
      b = mix(b, Math.min(255, orbB), orb);
    }
    // Soft glow outside the orb.
    const glow = Math.exp(-Math.pow((dist - 255) / 70, 2)) * 0.28 * (1 - orb);
    r = mix(r, 120, glow);
    g = mix(g, 190, glow);
    b = mix(b, 240, glow);

    px[i] = Math.round(r);
    px[i + 1] = Math.round(g);
    px[i + 2] = Math.round(b);
    px[i + 3] = Math.round(a * 255);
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
