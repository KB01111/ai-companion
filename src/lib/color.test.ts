import { describe, expect, it } from "vitest";

import { DEFAULT_PALETTE, oklchToSrgb, palettesEqual, parseCssColor } from "./color";

const close = (actual: readonly number[], expected: readonly number[], digits = 2) => {
  expected.forEach((value, i) => expect(actual[i]).toBeCloseTo(value, digits));
};

describe("oklchToSrgb", () => {
  it("maps the achromatic axis to grey and the extremes to black and white", () => {
    close(oklchToSrgb(0, 0, 0), [0, 0, 0]);
    close(oklchToSrgb(1, 0, 0), [1, 1, 1]);
    const grey = oklchToSrgb(0.6, 0, 123);
    expect(grey[0]).toBeCloseTo(grey[1], 3);
    expect(grey[1]).toBeCloseTo(grey[2], 3);
  });

  it("matches known OKLCH reference colours", () => {
    close(oklchToSrgb(0.628, 0.2577, 29.23), [1, 0, 0], 1); // sRGB red
    close(oklchToSrgb(0.452, 0.313, 264.05), [0, 0, 1], 1); // sRGB blue
  });

  it("clips out-of-gamut values into 0..1", () => {
    for (const channel of oklchToSrgb(0.7, 0.4, 150)) {
      expect(channel).toBeGreaterThanOrEqual(0);
      expect(channel).toBeLessThanOrEqual(1);
    }
  });
});

describe("parseCssColor", () => {
  it("parses the aurora tokens as written in tokens.css", () => {
    const teal = parseCssColor("oklch(0.72 0.12 195)");
    expect(teal).not.toBeNull();
    // Teal: green and blue dominate red.
    expect(teal![0]).toBeLessThan(teal![1]);
    expect(teal![0]).toBeLessThan(teal![2]);
  });

  it("accepts percentage lightness, an alpha part and surrounding space", () => {
    close(parseCssColor("  oklch(72% 0.12 195 / 0.5) ")!, parseCssColor("oklch(0.72 0.12 195)")!);
  });

  it("parses hex and rgb()", () => {
    close(parseCssColor("#50d7d7")!, [80 / 255, 215 / 255, 215 / 255], 3);
    close(parseCssColor("#fff")!, [1, 1, 1], 3);
    close(parseCssColor("rgb(255, 0, 128)")!, [1, 0, 128 / 255], 3);
  });

  it("returns null for anything else so callers keep their defaults", () => {
    expect(parseCssColor("")).toBeNull();
    expect(parseCssColor("var(--missing)")).toBeNull();
    expect(parseCssColor("color-mix(in oklch, red, blue)")).toBeNull();
  });
});

describe("palettesEqual", () => {
  it("compares by value", () => {
    expect(
      palettesEqual(DEFAULT_PALETTE, [
        [...DEFAULT_PALETTE[0]],
        [...DEFAULT_PALETTE[1]],
        [...DEFAULT_PALETTE[2]],
      ]),
    ).toBe(true);
    expect(
      palettesEqual(DEFAULT_PALETTE, [DEFAULT_PALETTE[0], DEFAULT_PALETTE[1], [0, 0, 0]]),
    ).toBe(false);
  });
});
