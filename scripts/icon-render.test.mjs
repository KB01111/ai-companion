import assert from "node:assert/strict";
import test from "node:test";
import { inflateSync } from "node:zlib";

import { BRAND, MARK, hexToRgb } from "../src/components/brand/mark-geometry.mjs";
import { encodeIco, encodePng, renderIcon, renderPng } from "./icon-render.mjs";

const pixel = (rgba, size, x, y) => [...rgba.subarray((y * size + x) * 4, (y * size + x) * 4 + 4)];

test("plated icon leaves a transparent safe margin and an opaque tile", () => {
  const size = 256;
  const rgba = renderIcon({ size, variant: "full" });
  assert.equal(pixel(rgba, size, 2, 2)[3], 0, "corner is outside the tile");
  assert.equal(pixel(rgba, size, size / 2, 8)[3], 0, "the ~10% margin is empty");
  assert.equal(pixel(rgba, size, size / 2, Math.round(size * 0.14))[3], 255, "tile edge is opaque");
});

test("the core is drawn in the shared brand gradient on every variant", () => {
  for (const variant of ["full", "small"]) {
    const size = 64;
    const rgba = renderIcon({ size, variant, plated: false });
    const [r, g, b, a] = pixel(rgba, size, size / 2, size / 2);
    assert.equal(a, 255);
    // The core sits mid-gradient: Midnight blue, well clear of the ice end and of the navy tile.
    assert.ok(b > g && g > r, `${variant} core is blue (${r},${g},${b})`);
    assert.ok(r < hexToRgb(BRAND.ice)[0] - 60, `${variant} core is not ice (${r},${g},${b})`);
  }
});

test("unplated icons are transparent outside the mark", () => {
  const rgba = renderIcon({ size: 32, variant: "small", plated: false });
  assert.equal(pixel(rgba, 32, 0, 0)[3], 0);
  assert.equal(pixel(rgba, 32, 16, 16)[3], 255);
  assert.ok(MARK.small.arcs[0].width / 64 >= 0.09);
});

test("encodes a valid PNG", () => {
  const png = renderPng({ size: 16, variant: "small" });
  assert.deepEqual([...png.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  assert.equal(png.readUInt32BE(16), 16);
  const idat = png.indexOf("IDAT");
  const length = png.readUInt32BE(idat - 4);
  assert.equal(inflateSync(png.subarray(idat + 4, idat + 4 + length)).length, (16 * 4 + 1) * 16);
});

test("the ICO carries PNG frames at the sizes it was given", () => {
  const sizes = [16, 24, 32, 48, 64, 256];
  const ico = encodeIco(
    sizes.map((size) => ({ size, png: encodePng(size, Buffer.alloc(size * size * 4)) })),
  );
  assert.equal(ico.readUInt16LE(2), 1, "icon type");
  assert.equal(ico.readUInt16LE(4), sizes.length);
  sizes.forEach((size, i) => {
    const entry = 6 + i * 16;
    assert.equal(ico[entry] || 256, size);
    const offset = ico.readUInt32LE(entry + 12);
    assert.equal(ico.subarray(offset + 1, offset + 4).toString(), "PNG");
  });
});
