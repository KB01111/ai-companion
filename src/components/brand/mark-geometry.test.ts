import { readFileSync } from "node:fs";
import { expect, it } from "vitest";

import {
  BRAND,
  CENTER,
  GRADIENT,
  GRID,
  MARK,
  TILE,
  arcPath,
  gradientAt,
  hexToRgb,
  markSvg,
  polar,
  sparkCenter,
  sparkPath,
} from "./mark-geometry.mjs";

/** OKLCH to sRGB hex (Bjorn Ottosson's matrices), the conversion the brand hex values come from. */
function oklchToHex(l: number, c: number, hue: number): string {
  const h = (hue * Math.PI) / 180;
  const a = c * Math.cos(h);
  const b = c * Math.sin(h);
  const l3 = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m3 = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s3 = (l - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const linear = [
    4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3,
    -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3,
    -0.0041960863 * l3 - 0.7034186147 * m3 + 1.707614701 * s3,
  ];
  return (
    "#" +
    linear
      .map((v) => {
        const x = Math.min(1, Math.max(0, v));
        const g = x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055;
        return Math.round(g * 255)
          .toString(16)
          .padStart(2, "0");
      })
      .join("")
  );
}

const channelDistance = (a: string, b: string) =>
  Math.max(...hexToRgb(a).map((v, i) => Math.abs(v - (hexToRgb(b)[i] ?? 0))));

const round2 = (n: number) => Math.round(n * 100) / 100;

it("keeps the brand hex values in step with the Midnight logo tokens", () => {
  const tokens = readFileSync("src/styles/tokens.css", "utf8");
  // The brand is the dark Midnight mark; the light theme and the other presets only recolour it.
  // The dark block lists two selectors (the root, and a preview element wearing it), so the match
  // runs from the first of them to the rule's opening brace.
  const midnight = /:root\.dark\[data-accent="midnight"\][^{]*\{[^}]*\}/.exec(tokens)?.[0] ?? "";
  const logo = (n: number) => {
    const match = new RegExp(`--logo-${n}:\\s*oklch\\(([\\d.]+)\\s+([\\d.]+)\\s+([\\d.]+)\\)`).exec(
      midnight,
    );
    if (!match) throw new Error(`--logo-${n} is not an oklch() token in dark Midnight`);
    return oklchToHex(Number(match[1]), Number(match[2]), Number(match[3]));
  };
  for (const [name, token] of [
    ["ice", logo(1)],
    ["blue", logo(2)],
    ["deep", logo(3)],
  ] as const) {
    expect(
      channelDistance(BRAND[name], token),
      `${name} drifted from its token`,
    ).toBeLessThanOrEqual(1);
  }
  expect(GRADIENT.stops.map(([, hex]) => hex)).toEqual([BRAND.ice, BRAND.blue, BRAND.deep]);
});

it("keeps the small variant legible at 16px: a heavy ring, a big core, no fine detail", () => {
  const small = MARK.small;
  expect(small.spark).toBeNull();
  expect(small.arcs).toHaveLength(1);
  for (const arc of small.arcs) expect(arc.width / GRID).toBeGreaterThanOrEqual(0.09);
  // The full mark is the same ring with the spark in its gap.
  expect(MARK.full.arcs.map((a) => a.id)).toEqual(["arc-outer"]);
  expect(MARK.full.spark).not.toBeNull();
});

it("fits every part inside the declared extent and leaves the tile its safe margin", () => {
  for (const shape of Object.values(MARK)) {
    for (const arc of shape.arcs) expect(arc.r + arc.width / 2).toBeLessThanOrEqual(shape.extent);
    if (shape.spark) {
      const c = sparkCenter(shape.spark);
      expect(Math.hypot(c.x - CENTER, c.y - CENTER) + shape.spark.r).toBeLessThanOrEqual(
        shape.extent + 1e-9,
      );
    }
  }
  expect(TILE.margin.full).toBeGreaterThanOrEqual(0.08);
  expect(TILE.margin.full).toBeLessThanOrEqual(0.12);
});

it("builds arcs that start and end on their radius, and a round spark", () => {
  const arc = MARK.full.arcs[0]!;
  const d = arcPath(arc);
  const start = polar(arc.r, arc.from);
  const end = polar(arc.r, arc.to);
  expect(d.startsWith(`M${round2(start.x)} ${round2(start.y)}A${arc.r}`)).toBe(true);
  expect(d.endsWith(`${round2(end.x)} ${round2(end.y)}`)).toBe(true);
  // The spark is an absolute path around its own centre, so it shares the mark's gradient space.
  const spark = MARK.full.spark!;
  const centre = sparkCenter(spark);
  expect(sparkPath(spark).startsWith(`M${round2(centre.x + spark.r)} ${round2(centre.y)}A`)).toBe(
    true,
  );
  // It sits in the middle of the ring's gap, clear of both round caps.
  const gap = 360 - (arc.to - arc.from);
  expect(spark.angle).toBe((arc.to + gap / 2) % 360);
  const clearance = ((gap / 2) * Math.PI * arc.r) / 180 - arc.width / 2 - spark.r;
  expect(clearance).toBeGreaterThan(spark.r);
});

it("samples the gradient between its stops", () => {
  expect(gradientAt(GRADIENT.x1, GRADIENT.y1)).toEqual(hexToRgb(BRAND.ice));
  expect(gradientAt(GRADIENT.x2, GRADIENT.y2)).toEqual(hexToRgb(BRAND.deep));
});

it("generates a standalone SVG from the same geometry (the favicon)", () => {
  const svg = markSvg("small", { tile: true });
  expect(svg).toContain(BRAND.ice);
  expect(svg).toContain(arcPath(MARK.small.arcs[0]!));
  expect(svg).toContain("<rect");
  expect(markSvg("full")).toContain(arcPath(MARK.full.arcs[0]!));
});
