import { afterEach, expect, it, vi } from "vitest";
const draw = vi.hoisted(() => vi.fn());
vi.mock("./renderer", () => ({
  AuroraRenderer: {
    create: async () => ({ draw, adapterName: "test", lost: new Promise(() => {}), destroy() {} }),
  },
}));
import { GraphicsEngine } from "./engine";
import { rendererConfig } from "../performance/profile";
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  draw.mockClear();
});

it("changes rendered frame rate and canvas resolution without restarting the engine", async () => {
  let now = 0;
  let nextFrame: FrameRequestCallback = () => {};
  vi.spyOn(performance, "now").mockImplementation(() => now);
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    nextFrame = callback;
    return 1;
  });
  vi.stubGlobal("cancelAnimationFrame", () => {});
  const config = (profile: "ultra" | "high" | "balanced" | "eco") =>
    rendererConfig({ profile, intensity: 0.6, reducedMotion: false, light: false });
  const canvas = { width: 1, height: 1 } as HTMLCanvasElement;
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(canvas, { width: 1000, height: 800 }, config("balanced"));
    for (const [profile, fps, width, height] of [
      ["ultra", 240, 1000, 800],
      ["high", 120, 800, 640],
      ["balanced", 60, 550, 440],
      ["eco", 30, 400, 320],
    ] as const) {
      engine.setConfig(config(profile));
      draw.mockClear();
      for (let frame = 0; frame < 240; frame++) {
        now += 1000 / 240;
        nextFrame(now);
      }
      expect(draw).toHaveBeenCalledTimes(fps);
      expect(canvas).toMatchObject({ width, height });
    }
  } finally {
    engine.destroy();
  }
});

function installRaf() {
  const state = { now: 0, next: (() => {}) as FrameRequestCallback };
  vi.spyOn(performance, "now").mockImplementation(() => state.now);
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    state.next = callback;
    return 1;
  });
  vi.stubGlobal("cancelAnimationFrame", () => {});
  return {
    tick(ms: number, count: number) {
      for (let i = 0; i < count; i++) {
        state.now += ms;
        state.next(state.now);
      }
    },
  };
}

it("honours an explicit max frame rate above or below the profile's cap", async () => {
  const raf = installRaf();
  const config = (maxFps: number) =>
    rendererConfig({ profile: "eco", maxFps, intensity: 0.6, reducedMotion: false, light: false });
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 100, height: 100 },
      config(0),
    );
    for (const [maxFps, expected] of [
      [0, 30], // Auto: eco's own cap
      [60, 60], // a chosen rate beats the eco cap
      [120, 120],
    ] as const) {
      engine.setConfig(config(maxFps));
      draw.mockClear();
      raf.tick(1000 / 240, 240);
      expect(draw).toHaveBeenCalledTimes(expected);
    }
  } finally {
    engine.destroy();
  }
});

it("lowers resolution and shader detail when frame pacing slips, and reports it", async () => {
  const raf = installRaf();
  const metrics = vi.fn();
  const canvas = { width: 1, height: 1 } as HTMLCanvasElement;
  const engine = new GraphicsEngine({ metrics, failed() {} });
  const config = rendererConfig({
    profile: "ultra",
    intensity: 0.6,
    reducedMotion: false,
    light: false,
  });
  try {
    await engine.init(canvas, { width: 1000, height: 800 }, config);
    raf.tick(1000 / 120, 400); // healthy 120 Hz
    expect(canvas.width).toBe(1000);
    expect(draw.mock.lastCall?.[0]).toMatchObject({ octaves: 4 });
    raf.tick(25, 90 * 8); // the display cadence collapses under load
    expect(canvas.width).toBeLessThan(1000);
    expect(draw.mock.lastCall?.[0].octaves).toBeLessThan(4);
    expect(metrics.mock.lastCall?.[0].quality).toBeGreaterThan(0);
  } finally {
    engine.destroy();
  }
});

it("renders static frames and runs no animation loop under reduced motion", async () => {
  let scheduled = 0;
  vi.stubGlobal("requestAnimationFrame", () => ++scheduled);
  vi.stubGlobal("cancelAnimationFrame", () => {});
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  await engine.init(
    { width: 1, height: 1 } as HTMLCanvasElement,
    { width: 100, height: 100 },
    rendererConfig({
      profile: "ultra",
      maxFps: 240,
      intensity: 0.6,
      reducedMotion: true,
      light: false,
    }),
  );
  engine.setVisual("streaming"); // a state change redraws once, still without a loop
  expect(scheduled).toBe(0);
  expect(draw).toHaveBeenCalledTimes(2);
  engine.destroy();
});

it("draws zero frames while suspended, including initialization, resize and config updates", async () => {
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  const config = rendererConfig({
    profile: "balanced",
    intensity: 0.6,
    reducedMotion: true,
    light: false,
  });
  engine.suspend();
  await engine.init(
    { width: 1, height: 1 } as HTMLCanvasElement,
    { width: 420, height: 600 },
    config,
  );
  engine.resize(500, 700);
  engine.setConfig(config);
  expect(draw).not.toHaveBeenCalled();
  engine.resume();
  expect(draw).toHaveBeenCalledTimes(1);
  engine.destroy();
});
