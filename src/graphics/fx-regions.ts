import { MAX_FX_REGIONS, type FxKind, type FxRegion } from "./protocol";

/**
 * Elements that want a GPU effect drawn around or into them (the composer's rim, a working orb, a
 * logo halo). Components register an element here; the graphics controller measures the elements
 * and forwards plain rectangles to the render engine. Nothing in this file touches the GPU.
 */
export interface FxEntry {
  kind: FxKind;
  element: HTMLElement;
  /** 0..1 target strength; the engine fades toward it. */
  level: number;
}

type Listener = () => void;

export class FxRegistry {
  private readonly entries = new Map<number, FxEntry>();
  private readonly listeners = new Set<Listener>();
  private nextId = 1;

  add(entry: FxEntry): number {
    const id = this.nextId++;
    this.entries.set(id, entry);
    this.emit();
    return id;
  }

  update(id: number, patch: Partial<Pick<FxEntry, "kind" | "level">>): void {
    const current = this.entries.get(id);
    if (!current) return;
    if (
      (patch.kind === undefined || patch.kind === current.kind) &&
      (patch.level === undefined || patch.level === current.level)
    ) {
      return;
    }
    this.entries.set(id, { ...current, ...patch });
    this.emit();
  }

  remove(id: number): void {
    if (this.entries.delete(id)) this.emit();
  }

  list(): ReadonlyArray<readonly [number, FxEntry]> {
    return [...this.entries];
  }

  subscribe = (listener: Listener): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private emit(): void {
    this.listeners.forEach((l) => l());
  }
}

/** The page-wide registry; one per window, shared by every component. */
export const fxRegistry = new FxRegistry();

interface Origin {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** A computed `border-radius` as pixels for an element of the given size (percentages resolve). */
export function cornerRadius(element: Element, width: number, height: number): number {
  const raw = getComputedStyle(element).borderTopLeftRadius.split(" ")[0] ?? "0";
  const value = parseFloat(raw);
  if (!Number.isFinite(value)) return 0;
  return raw.endsWith("%") ? (value / 100) * Math.min(width, height) : value;
}

/**
 * Measure registered elements into overlay regions in device pixels, relative to the window
 * container. Elements with no box, or entirely outside the window, are skipped.
 */
export function measureRegions(
  entries: ReadonlyArray<readonly [number, FxEntry]>,
  origin: Origin,
  dpr: number,
): FxRegion[] {
  const regions: FxRegion[] = [];
  for (const [id, entry] of entries) {
    if (regions.length >= MAX_FX_REGIONS) break;
    const rect = entry.element.getBoundingClientRect();
    if (rect.width < 1 || rect.height < 1) continue;
    const x = rect.left - origin.left;
    const y = rect.top - origin.top;
    if (x + rect.width < 0 || y + rect.height < 0 || x > origin.width || y > origin.height) {
      continue;
    }
    let left = origin.left;
    let top = origin.top;
    let right = left + origin.width;
    let bottom = top + origin.height;
    for (let parent = entry.element.parentElement; parent; parent = parent.parentElement) {
      const style = getComputedStyle(parent);
      if (style.visibility === "hidden" || style.display === "none") {
        right = left;
        break;
      }
      const clipsX = /^(auto|scroll|hidden|clip)$/.test(style.overflowX || style.overflow);
      const clipsY = /^(auto|scroll|hidden|clip)$/.test(style.overflowY || style.overflow);
      if (!clipsX && !clipsY) continue;
      const box = parent.getBoundingClientRect();
      if (clipsX) {
        left = Math.max(left, box.left + parent.clientLeft);
        right = Math.min(right, box.left + parent.clientLeft + parent.clientWidth);
      }
      if (clipsY) {
        top = Math.max(top, box.top + parent.clientTop);
        bottom = Math.min(bottom, box.top + parent.clientTop + parent.clientHeight);
      }
    }
    if (
      right <= left ||
      bottom <= top ||
      rect.left + rect.width <= left ||
      rect.top + rect.height <= top ||
      rect.left >= right ||
      rect.top >= bottom
    )
      continue;
    regions.push({
      id,
      kind: entry.kind,
      x: x * dpr,
      y: y * dpr,
      width: rect.width * dpr,
      height: rect.height * dpr,
      radius: cornerRadius(entry.element, rect.width, rect.height) * dpr,
      level: Math.min(1, Math.max(0, entry.level)),
      clip: {
        x: (left - origin.left) * dpr,
        y: (top - origin.top) * dpr,
        width: (right - left) * dpr,
        height: (bottom - top) * dpr,
      },
    });
  }
  return regions;
}
