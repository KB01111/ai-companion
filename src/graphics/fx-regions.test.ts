import { afterEach, describe, expect, it, vi } from "vitest";

import { cornerRadius, FxRegistry, measureRegions, type FxEntry } from "./fx-regions";

function element(rect: Partial<DOMRect>, radius = "0px"): HTMLElement {
  const el = document.createElement("div");
  el.style.borderTopLeftRadius = radius;
  vi.spyOn(el, "getBoundingClientRect").mockReturnValue({
    left: 0,
    top: 0,
    width: 0,
    height: 0,
    ...rect,
  } as DOMRect);
  return el;
}

const origin = { left: 0, top: 0, width: 1000, height: 800 };

afterEach(() => vi.restoreAllMocks());

describe("FxRegistry", () => {
  it("assigns increasing ids and notifies on add, update and remove", () => {
    const registry = new FxRegistry();
    const listener = vi.fn();
    registry.subscribe(listener);
    const a = registry.add({ kind: "rim", element: element({}), level: 1 });
    const b = registry.add({ kind: "halo", element: element({}), level: 0.5 });
    expect(b).toBeGreaterThan(a);
    registry.update(a, { level: 0.2 });
    registry.remove(b);
    expect(listener).toHaveBeenCalledTimes(4);
    expect(registry.list().map(([id]) => id)).toEqual([a]);
  });

  it("does not notify for no-op updates or unknown ids", () => {
    const registry = new FxRegistry();
    const id = registry.add({ kind: "rim", element: element({}), level: 1 });
    const listener = vi.fn();
    registry.subscribe(listener);
    registry.update(id, { level: 1, kind: "rim" });
    registry.update(999, { level: 0 });
    registry.remove(999);
    expect(listener).not.toHaveBeenCalled();
  });

  it("stops notifying after unsubscribe", () => {
    const registry = new FxRegistry();
    const listener = vi.fn();
    registry.subscribe(listener)();
    registry.add({ kind: "orb", element: element({}), level: 1 });
    expect(listener).not.toHaveBeenCalled();
  });
});

describe("measureRegions", () => {
  it("clips a partially visible effect to its ancestor scrollport and drops hidden effects", () => {
    const parent = element({ left: 20, top: 40, width: 100, height: 80 });
    parent.style.overflow = "auto";
    parent.style.overflowX = "auto";
    parent.style.overflowY = "auto";
    Object.defineProperties(parent, { clientWidth: { value: 100 }, clientHeight: { value: 80 } });
    const child = element({ left: 30, top: 100, width: 20, height: 40 });
    parent.append(child);
    const entries: [number, FxEntry][] = [[1, { kind: "orb", element: child, level: 1 }]];
    expect(measureRegions(entries, origin, 2)[0]).toMatchObject({
      x: 60,
      y: 200,
      width: 40,
      height: 80,
      clip: { x: 40, y: 80, width: 200, height: 160 },
    });
    vi.mocked(child.getBoundingClientRect).mockReturnValue({
      left: 30,
      top: 150,
      width: 20,
      height: 40,
    } as DOMRect);
    expect(measureRegions(entries, origin, 1)).toHaveLength(0);
  });
  const entry = (rect: Partial<DOMRect>, level = 1, radius?: string): [number, FxEntry] => [
    1,
    { kind: "rim", element: element(rect, radius), level },
  ];

  it("converts to device pixels relative to the window container", () => {
    const [region] = measureRegions(
      [entry({ left: 120, top: 90, width: 400, height: 60 }, 1, "16px")],
      { left: 20, top: 40, width: 1000, height: 800 },
      2,
    );
    expect(region).toMatchObject({ id: 1, kind: "rim", x: 200, y: 100, width: 800, height: 120 });
    expect(region?.radius).toBe(32);
  });

  it("skips boxless and off-window elements and clamps the level", () => {
    const regions = measureRegions(
      [
        entry({ left: 10, top: 10, width: 0, height: 20 }),
        entry({ left: 2000, top: 10, width: 50, height: 50 }),
        entry({ left: -200, top: 10, width: 100, height: 50 }),
        entry({ left: 10, top: 10, width: 50, height: 50 }, 3),
      ],
      origin,
      1,
    );
    expect(regions).toHaveLength(1);
    expect(regions[0]?.level).toBe(1);
  });

  it("keeps at most eight regions", () => {
    const many = Array.from({ length: 12 }, (_, i): [number, FxEntry] => [
      i + 1,
      { kind: "halo", element: element({ left: 10, top: 10, width: 20, height: 20 }), level: 1 },
    ]);
    expect(measureRegions(many, origin, 1)).toHaveLength(8);
  });
});

describe("cornerRadius", () => {
  it("resolves pixel and percentage radii", () => {
    expect(cornerRadius(element({}, "12px"), 100, 40)).toBe(12);
    expect(cornerRadius(element({}, "50%"), 100, 40)).toBe(20);
    expect(cornerRadius(element({}), 100, 40)).toBe(0);
  });
});
