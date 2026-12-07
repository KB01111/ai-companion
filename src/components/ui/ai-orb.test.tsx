import { act, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { HeliosOrb } from "@/components/brand/HeliosOrb";
import { visibilityStore } from "@/features/window-controls/window-state";

/*
 * The orb must stop asking for frames for a hidden window, a hidden document or reduced motion.
 * These tests stand in a minimal fake for three.js
 * (jsdom has no WebGL) and count requestAnimationFrame calls.
 */

vi.mock("three", () => {
  class Vector2 {
    x = 0;
    y = 0;
    constructor(x = 0, y = 0) {
      this.x = x;
      this.y = y;
    }
    set(x: number, y: number) {
      this.x = x;
      this.y = y;
      return this;
    }
    lerp() {
      return this;
    }
  }
  class Color {
    set() {
      return this;
    }
  }
  class WebGLRenderer {
    domElement = document.createElement("canvas");
    setClearColor() {}
    setPixelRatio() {}
    setSize() {}
    getDrawingBufferSize(target: Vector2) {
      return target.set(100, 100);
    }
    render() {}
    dispose() {}
  }
  class Disposable {
    setAttribute() {}
    dispose() {}
  }
  class Scene {
    add() {}
  }
  class Mesh {
    frustumCulled = true;
  }
  return {
    Vector2,
    Color,
    WebGLRenderer,
    Scene,
    Mesh,
    OrthographicCamera: class {},
    BufferGeometry: Disposable,
    BufferAttribute: class {},
    ShaderMaterial: Disposable,
    SRGBColorSpace: "srgb",
    NoToneMapping: 0,
  };
});

import { AiOrb } from "./ai-orb";

const frames = new Map<number, FrameRequestCallback>();
let requested = 0;
let reduced = false;
let forced = false;
const motionListeners = new Set<() => void>();

/** Run the frames that are due, as the browser would on its next paint. */
function paint(count = 1) {
  for (let i = 0; i < count; i++) {
    const due = [...frames.values()];
    frames.clear();
    for (const frame of due) frame(performance.now() + 16);
  }
}

beforeEach(() => {
  frames.clear();
  requested = 0;
  reduced = false;
  forced = false;
  visibilityStore.set(false);
  motionListeners.clear();
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    requested++;
    frames.set(requested, cb);
    return requested;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("matchMedia", (query: string) => ({
    get matches() {
      if (query.includes("reduced-motion")) return reduced;
      return query.includes("forced-colors") && forced;
    },
    addEventListener: (_: string, listener: () => void) => {
      if (query.includes("reduced-motion")) motionListeners.add(listener);
    },
    removeEventListener: (_: string, listener: () => void) => motionListeners.delete(listener),
  }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  Object.defineProperty(document, "hidden", { configurable: true, value: false });
});

async function mount(props: Parameters<typeof AiOrb>[0] = {}) {
  const view = render(<AiOrb {...props} />);
  await waitFor(() =>
    expect(view.container.firstElementChild).toHaveAttribute("data-render-state", "ready"),
  );
  return view;
}

describe("AiOrb frame loop", () => {
  it("keeps requesting frames while it animates", async () => {
    await mount();
    paint(5);
    expect(frames.size).toBe(1);
    expect(requested).toBeGreaterThanOrEqual(6);
  });

  it("requests no frames under reduced motion, and resumes when it is turned off", async () => {
    reduced = true;
    await mount();
    paint(3);
    expect(requested).toBe(0);

    reduced = false;
    act(() => motionListeners.forEach((listener) => listener()));
    expect(frames.size).toBe(1);

    reduced = true;
    act(() => motionListeners.forEach((listener) => listener()));
    expect(frames.size).toBe(0);
  });

  it("stops in a hidden document and resumes when it is shown", async () => {
    await mount();
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(frames.size).toBe(0);
    const stopped = requested;
    paint(3);
    expect(requested).toBe(stopped);

    Object.defineProperty(document, "hidden", { configurable: true, value: false });
    act(() => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(frames.size).toBe(1);
  });

  it("requests no frames when it has nothing to animate", async () => {
    await mount({ speed: 0, interactive: false });
    paint(3);
    expect(requested).toBe(0);
  });

  it("stops the welcome orb when the native window becomes hidden", async () => {
    const view = render(<HeliosOrb />);
    expect(view.container.firstElementChild).toHaveAttribute("data-still");
    expect(requested).toBe(0);

    act(() => visibilityStore.set(true));
    await waitFor(() =>
      expect(view.container.firstElementChild).toHaveAttribute("data-render-state", "ready"),
    );
    expect(frames.size).toBe(1);

    act(() => visibilityStore.set(false));
    expect(document.hidden).toBe(false);
    expect(view.container.firstElementChild).toHaveAttribute("data-still");
    expect(frames.size).toBe(0);

    act(() => visibilityStore.set(true));
    await waitFor(() => expect(frames.size).toBe(1));
  });

  it("uses the static fallback in forced colors", () => {
    visibilityStore.set(true);
    forced = true;
    const view = render(<HeliosOrb />);
    expect(view.container.firstElementChild).toHaveAttribute("data-still");
    expect(requested).toBe(0);
  });
});
