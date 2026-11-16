/** sRGB channels in 0..1 (display-encoded, as written to a non-sRGB canvas format). */
export type Rgb = readonly [number, number, number];
export type Palette = readonly [Rgb, Rgb, Rgb];

const clamp01 = (v: number) => Math.min(1, Math.max(0, v));

const encode = (linear: number) => {
  const v = clamp01(linear);
  return v <= 0.0031308 ? 12.92 * v : 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
};

/** OKLCH (lightness 0..1, chroma, hue in degrees) to display sRGB. Out-of-gamut values are clipped. */
export function oklchToSrgb(l: number, c: number, hDeg: number): Rgb {
  const h = (hDeg * Math.PI) / 180;
  const a = c * Math.cos(h);
  const b = c * Math.sin(h);
  const l_ = l + 0.3963377774 * a + 0.2158037573 * b;
  const m_ = l - 0.1055613458 * a - 0.0638541728 * b;
  const s_ = l - 0.0894841775 * a - 1.291485548 * b;
  const l3 = l_ ** 3;
  const m3 = m_ ** 3;
  const s3 = s_ ** 3;
  return [
    encode(4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3),
    encode(-1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3),
    encode(-0.0041960863 * l3 - 0.7034186147 * m3 + 1.707614701 * s3),
  ];
}

/**
 * The default (Midnight) background colours, blue / ice / indigo: used when a theme token cannot
 * be read or parsed. The same values as `--aurora-1/2/3` under `data-accent="midnight"`.
 */
export const DEFAULT_PALETTE: Palette = [
  oklchToSrgb(0.62, 0.19, 258),
  oklchToSrgb(0.88, 0.06, 230),
  oklchToSrgb(0.54, 0.18, 282),
];

const OKLCH = /^oklch\(\s*([\d.]+)(%?)\s+([\d.]+)\s+([\d.]+)(?:deg)?\s*(?:\/\s*[\d.%]+\s*)?\)$/i;
const HEX = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i;
const RGB = /^rgba?\(\s*(\d+)[\s,]+(\d+)[\s,]+(\d+)/i;

/** Parse the colour syntaxes the theme uses (`oklch()`, hex, `rgb()`); null when unrecognised. */
export function parseCssColor(value: string): Rgb | null {
  const text = value.trim();
  const ok = OKLCH.exec(text);
  if (ok) {
    const lightness = Number(ok[1]) / (ok[2] === "%" ? 100 : 1);
    return oklchToSrgb(lightness, Number(ok[3]), Number(ok[4]));
  }
  const hex = HEX.exec(text);
  if (hex?.[1]) {
    const short = hex[1];
    const digits = short.length === 3 ? [...short].map((d) => d + d).join("") : short;
    const n = parseInt(digits, 16);
    return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
  }
  const rgb = RGB.exec(text);
  if (rgb) return [Number(rgb[1]) / 255, Number(rgb[2]) / 255, Number(rgb[3]) / 255];
  return null;
}

const rgbEqual = (a: Rgb, b: Rgb) => a[0] === b[0] && a[1] === b[1] && a[2] === b[2];

export function palettesEqual(a: Palette, b: Palette): boolean {
  return rgbEqual(a[0], b[0]) && rgbEqual(a[1], b[1]) && rgbEqual(a[2], b[2]);
}
