// The Helios mark: the single source of its geometry and brand colours.
//
// Imported by the React <Logo>, by scripts/make-icon.mjs (the app icon, tray icon and MSIX assets)
// and by the favicon generator, so the in-app SVG and every raster can no longer drift apart.
// It is plain data plus tiny path builders so it runs unchanged in the browser and in Node.
//
// All coordinates are on a 64-unit grid. Angles are in degrees, clockwise from 3 o'clock (the
// screen y axis points down), which is also the direction SVG arcs sweep with sweep-flag 1.

export const GRID = 64;
export const CENTER = GRID / 2;

/**
 * Brand colours as sRGB hex. The three aurora colours are the dark-theme `--aurora-1/2/3` tokens in
 * src/styles/tokens.css converted from OKLCH (a unit test keeps them in step). The rest only exist
 * for the raster tile and the state tints.
 */
export const BRAND = {
  teal: "#16bbbc",
  indigo: "#648eed",
  orchid: "#c282d0",
  hot: "#f3fbff", // the sun's white-hot centre
  tileTop: "#1b1d25",
  tileBottom: "#0c0d11",
  warning: "#edb345",
  danger: "#f66c6d",
};

/** Teal to indigo to orchid along the diagonal, interpolated in sRGB like SVG does. */
export const GRADIENT = {
  x1: 10,
  y1: 8,
  x2: 54,
  y2: 56,
  stops: [
    [0, BRAND.teal],
    [0.52, BRAND.indigo],
    [1, BRAND.orchid],
  ],
};

/**
 * The glyph: a sun, one orbit ring, and a companion (the spark) travelling in the ring's gap.
 * Three round shapes and nothing else, so it stays calm next to text and survives small sizes.
 * Each part is separate so <Logo> can animate it on its own.
 *
 * `extent` is the largest distance of any part from the centre; renderers scale the grid so the
 * extent fills a fixed share of the tile. The small variant drops the spark and thickens the ring
 * so it still reads at 16px (stroke >= 9% of the grid).
 */
export const MARK = {
  full: {
    extent: 27.2,
    core: { r: 10, hot: 0.4 },
    // The gap is 68 degrees wide and centred on the spark, at the upper right.
    arcs: [{ id: "arc-outer", r: 23, width: 5.6, from: 350, to: 642 }],
    spark: { r: 4.2, orbit: 23, angle: 316 },
  },
  small: {
    extent: 24.8,
    core: { r: 9.6, hot: 0 },
    arcs: [{ id: "arc-outer", r: 21.6, width: 6.4, from: 350, to: 642 }],
    spark: null,
  },
};

/** Where the tile sits in the icon canvas, as fractions of the canvas. */
export const TILE = {
  /** Gap between the canvas edge and the tile: the ~10% safe margin of the full-size icon. */
  margin: { full: 0.1, small: 0.04 },
  /** Corner radius as a share of the tile side. */
  radius: 0.225,
  /** Share of the tile the mark's extent may fill (a radius, so 0.4 is 80% of the side). */
  fill: { full: 0.4, small: 0.44 },
};

const round = (n) => Math.round(n * 100) / 100;

export function polar(radius, degrees, cx = CENTER, cy = CENTER) {
  const a = (degrees * Math.PI) / 180;
  return { x: cx + radius * Math.cos(a), y: cy + radius * Math.sin(a) };
}

/** SVG path data for one ring arc (stroke it with round caps). */
export function arcPath({ r, from, to }) {
  const start = polar(r, from);
  const end = polar(r, to);
  const large = Math.abs(to - from) > 180 ? 1 : 0;
  return `M${round(start.x)} ${round(start.y)}A${r} ${r} 0 ${large} 1 ${round(end.x)} ${round(end.y)}`;
}

export function sparkCenter({ orbit, angle }) {
  return polar(orbit, angle);
}

/**
 * SVG path data for the spark, a round dot at its place on the grid. The coordinates are absolute
 * (not a translated shape) so the userSpaceOnUse gradient lines up with the other parts.
 */
export function sparkPath(spark) {
  const { r } = spark;
  const at = sparkCenter(spark);
  const [left, right, y] = [round(at.x - r), round(at.x + r), round(at.y)];
  return `M${right} ${y}A${r} ${r} 0 1 1 ${left} ${y}A${r} ${r} 0 1 1 ${right} ${y}Z`;
}

/** Colour of the diagonal gradient at a grid position, as [r, g, b] 0-255. */
export function gradientAt(x, y) {
  const dx = GRADIENT.x2 - GRADIENT.x1;
  const dy = GRADIENT.y2 - GRADIENT.y1;
  const t = Math.min(
    1,
    Math.max(0, ((x - GRADIENT.x1) * dx + (y - GRADIENT.y1) * dy) / (dx * dx + dy * dy)),
  );
  const stops = GRADIENT.stops.map(([at, hex]) => [at, hexToRgb(hex)]);
  for (let i = 1; i < stops.length; i++) {
    const [t1, c1] = stops[i];
    const [t0, c0] = stops[i - 1];
    if (t <= t1) {
      const k = (t - t0) / (t1 - t0);
      return c0.map((v, n) => v + (c1[n] - v) * k);
    }
  }
  return stops[stops.length - 1][1];
}

export function hexToRgb(hex) {
  const n = Number.parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** The mark as a standalone SVG string (favicon, docs). `tile` adds the rounded dark plate. */
export function markSvg(variant = "full", { tile = false, size = 64 } = {}) {
  const m = MARK[variant];
  const g = GRADIENT;
  const stops = g.stops.map(([at, hex]) => `<stop offset="${at}" stop-color="${hex}"/>`).join("");
  const body = [
    ...m.arcs.map(
      (a) =>
        `<path d="${arcPath(a)}" stroke="url(#g)" stroke-width="${a.width}" stroke-linecap="round" fill="none"/>`,
    ),
    m.spark ? `<path d="${sparkPath(m.spark)}" fill="url(#g)"/>` : "",
    `<circle cx="${CENTER}" cy="${CENTER}" r="${m.core.r}" fill="url(#g)"/>`,
    m.core.hot ? `<circle cx="${CENTER}" cy="${CENTER}" r="${m.core.r}" fill="url(#h)"/>` : "",
  ].join("");
  const defs =
    `<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="${g.x1}" y1="${g.y1}" x2="${g.x2}" y2="${g.y2}">${stops}</linearGradient>` +
    (m.core.hot
      ? `<radialGradient id="h"><stop offset="0" stop-color="${BRAND.hot}" stop-opacity="${m.core.hot}"/><stop offset="1" stop-color="${BRAND.hot}" stop-opacity="0"/></radialGradient>`
      : "") +
    (tile
      ? `<linearGradient id="t" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${BRAND.tileTop}"/><stop offset="1" stop-color="${BRAND.tileBottom}"/></linearGradient>`
      : "");
  if (!tile) {
    // Scale about the centre so the extent fills the canvas as the unplated raster icons do.
    const k = (0.48 * GRID) / m.extent;
    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${GRID} ${GRID}" width="${size}" height="${size}"><defs>${defs}</defs><g transform="translate(${CENTER} ${CENTER}) scale(${round(k)}) translate(${-CENTER} ${-CENTER})">${body}</g></svg>`;
  }
  // Tile mode: scale the grid so the extent fills the tile the same way the raster icon does.
  const margin = TILE.margin[variant] * GRID;
  const side = GRID - 2 * margin;
  const k = (TILE.fill[variant] * side) / m.extent;
  return (
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${GRID} ${GRID}" width="${size}" height="${size}"><defs>${defs}</defs>` +
    `<rect x="${round(margin)}" y="${round(margin)}" width="${round(side)}" height="${round(side)}" rx="${round(side * TILE.radius)}" fill="url(#t)"/>` +
    `<g transform="translate(${CENTER} ${CENTER}) scale(${round(k)}) translate(${-CENTER} ${-CENTER})">${body}</g></svg>`
  );
}
