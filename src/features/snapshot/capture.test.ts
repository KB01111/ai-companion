import { expect, it } from "vitest";
import { normalizeRect, toImagePixels } from "./capture";

it("normalizes a drag in any direction and keeps it inside the image", () => {
  expect(normalizeRect({ x: 50, y: 40 }, { x: 10, y: -5 }, { width: 100, height: 80 })).toEqual({
    x: 10,
    y: 0,
    width: 40,
    height: 40,
  });
  expect(normalizeRect({ x: 90, y: 70 }, { x: 140, y: 120 }, { width: 100, height: 80 })).toEqual({
    x: 90,
    y: 70,
    width: 10,
    height: 10,
  });
});

it("maps a selection on the scaled preview to the screenshot's own pixels", () => {
  const rect = toImagePixels(
    { x: 10, y: 20, width: 100, height: 50 },
    { width: 960, height: 540 },
    { width: 1920, height: 1080 },
  );
  expect(rect).toEqual({ x: 20, y: 40, width: 200, height: 100 });
});
