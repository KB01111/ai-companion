import { afterEach, expect, it, vi } from "vitest";
const draw = vi.hoisted(() => vi.fn());
const fxDraw = vi.hoisted(() => vi.fn());
const auroraCreate = vi.hoisted(() => vi.fn());
const submit = vi.hoisted(() => vi.fn());
vi.mock("./gpu-context", () => ({
  GpuContext: {
    create: async () => ({
      adapterName: "test",
      lost: new Promise(() => {}),
      destroy() {},
      device: {
        // The mocked passes do not record anything; this only lets the engine finish and submit
        // the one command buffer it shares between them.
        createCommandEncoder: () => ({ finish: () => ({}) }),
        queue: { submit },
      },
    }),
  },
}));
vi.mock("./renderer", () => ({
  AuroraRenderer: { create: (...args: unknown[]) => auroraCreate(...args) },
}));
vi.mock("./fx-renderer", () => ({
  FxRenderer: { create: async () => ({ draw: fxDraw, destroy() {} }) },
}));
auroraCreate.mockImplementation(async () => ({ draw, destroy() {} }));
import { GraphicsEngine, shouldRunLoop } from "./engine";
import { rendererConfig } from "../performance/profile";
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  draw.mockClear();
  fxDraw.mockClear();
  auroraCreate.mockClear();
  submit.mockClear();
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
    // Finish the display probe so the per-profile frame counts are not reduced by it.
    for (let frame = 0; frame < 11; frame++) {
      now += 1000 / 240;
      nextFrame(now);
    }
    for (const [profile, fps, width, height] of [
      ["ultra", 240, 750, 600],
      ["high", 120, 650, 520],
      ["balanced", 60, 550, 440],
      ["eco", 30, 400, 320],
    ] as const) {
      engine.setConfig(config(profile));
      submit.mockClear();
      for (let frame = 0; frame < 240; frame++) {
        now += 1000 / 240;
        nextFrame(now);
      }
      // One submission per rendered frame (the aurora itself redraws less often; see below).
      expect(submit).toHaveBeenCalledTimes(fps);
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

/**
 * Complete the engine's display probe. The first tick schedules it and the next ten measure the
 * cadence with the GPU idle, so it must run at the display rate the test is simulating.
 */
function settleProbe(raf: ReturnType<typeof installRaf>, hz = 240) {
  raf.tick(1000 / hz, 11);
}

it("submits every pass in one command buffer per frame", async () => {
  const raf = installRaf();
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 100, height: 100 },
      rendererConfig({
        profile: "ultra",
        maxFps: 240,
        intensity: 0.6,
        reducedMotion: false,
        light: false,
      }),
      { width: 1, height: 1 } as HTMLCanvasElement,
    );
    draw.mockClear();
    settleProbe(raf);
    submit.mockClear();
    draw.mockClear();
    raf.tick(1000 / 240, 10);
    // The slow aurora only redraws every few frames at rest; the frames still submit once each.
    expect(draw.mock.calls.length).toBeLessThanOrEqual(2);
    // All passes share one command buffer: the aurora and the overlay can never land in
    // different frames, and the queue sees one submission instead of three.
    expect(submit).toHaveBeenCalledTimes(10);
  } finally {
    engine.destroy();
  }
});

it("redraws the slow aurora at 30 Hz at rest and 60 Hz while a tool effect runs", async () => {
  const raf = installRaf();
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 100, height: 100 },
      rendererConfig({
        profile: "ultra",
        maxFps: 240,
        intensity: 0.6,
        reducedMotion: false,
        light: false,
      }),
    );
    settleProbe(raf);
    draw.mockClear();
    raf.tick(1000 / 240, 240); // one second at 240 Hz
    expect(draw.mock.calls.length).toBeGreaterThanOrEqual(29);
    expect(draw.mock.calls.length).toBeLessThanOrEqual(31);

    engine.setActivity("web");
    raf.tick(1000 / 240, 24); // let the effect start
    draw.mockClear();
    raf.tick(1000 / 240, 240);
    expect(draw.mock.calls.length).toBeGreaterThanOrEqual(58);
    expect(draw.mock.calls.length).toBeLessThanOrEqual(61);
  } finally {
    engine.destroy();
  }
});

it("redraws the throttled aurora on the next frame after a resize clears the canvas", async () => {
  const raf = installRaf();
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 100, height: 100 },
      rendererConfig({
        profile: "ultra",
        maxFps: 240,
        intensity: 0.6,
        reducedMotion: false,
        light: false,
      }),
    );
    settleProbe(raf);
    raf.tick(1000 / 240, 3); // the aurora has just drawn; the next frames are throttled out
    draw.mockClear();
    engine.resize(200, 150);
    raf.tick(1000 / 240, 1);
    expect(draw).toHaveBeenCalledTimes(1);
  } finally {
    engine.destroy();
  }
});

it("probes the display with the GPU idle before drawing animated frames", async () => {
  const raf = installRaf();
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 100, height: 100 },
      rendererConfig({
        profile: "ultra",
        maxFps: 240,
        intensity: 0.6,
        reducedMotion: false,
        light: false,
      }),
    );
    draw.mockClear();
    submit.mockClear();
    raf.tick(1000 / 240, 10);
    // The static frame from init is on screen; the probe deliberately draws nothing so the
    // measured cadence is the display's, not the shader's.
    expect(draw).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
    raf.tick(1000 / 240, 1);
    expect(submit).toHaveBeenCalledTimes(1);
    expect(draw).toHaveBeenCalledTimes(1); // the first animated frame draws everything
    raf.tick(1000 / 240, 1);
    expect(submit).toHaveBeenCalledTimes(2);
  } finally {
    engine.destroy();
  }
});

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
    settleProbe(raf);
    for (const [maxFps, expected] of [
      [0, 30], // Auto: eco's own cap
      [60, 60], // a chosen rate beats the eco cap
      [120, 120],
    ] as const) {
      engine.setConfig(config(maxFps));
      submit.mockClear();
      raf.tick(1000 / 240, 240);
      expect(submit).toHaveBeenCalledTimes(expected);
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
    settleProbe(raf, 120);
    raf.tick(1000 / 120, 400); // healthy 120 Hz
    expect(canvas.width).toBe(750); // Ultra renders the soft aurora at 0.75
    expect(draw.mock.lastCall?.[0]).toMatchObject({ octaves: 4 });
    raf.tick(25, 90 * 8); // the display cadence collapses under load
    expect(canvas.width).toBeLessThan(750);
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

it("runs the pause decision only while ready, visible, alive and animated", () => {
  const ready = {
    rendererReady: true,
    suspended: false,
    destroyed: false,
    reducedMotion: false,
  };
  expect(shouldRunLoop(ready)).toBe(true);
  // Each condition alone must stop the loop.
  expect(shouldRunLoop({ ...ready, rendererReady: false })).toBe(false);
  expect(shouldRunLoop({ ...ready, suspended: true })).toBe(false);
  expect(shouldRunLoop({ ...ready, destroyed: true })).toBe(false);
  expect(shouldRunLoop({ ...ready, reducedMotion: true })).toBe(false);
});

it("stops the animation loop when the window is hidden and resumes drawing on show", async () => {
  const raf = installRaf();
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 1000, height: 800 },
      rendererConfig({
        profile: "balanced",
        intensity: 0.6,
        reducedMotion: false,
        light: false,
      }),
    );
    settleProbe(raf);
    raf.tick(1000 / 60, 10);
    expect(submit.mock.calls.length).toBeGreaterThan(0);

    engine.suspend(); // the window is hidden: not throttled, stopped
    raf.tick(1000 / 60, 60);
    const hidden = submit.mock.calls.length;
    expect(hidden).toBeGreaterThan(0);

    engine.resume();
    settleProbe(raf);
    raf.tick(1000 / 60, 5);
    expect(submit.mock.calls.length).toBe(hidden + 5);
  } finally {
    engine.destroy();
  }
});

const region = (id: number, level = 1) => ({
  id,
  kind: "rim" as const,
  x: 100,
  y: 200,
  width: 400,
  height: 80,
  radius: 24,
  level,
});

it("draws the ambient effects overlay at 60 Hz while the aurora runs at 240", async () => {
  const raf = installRaf();
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 1000, height: 800 },
      rendererConfig({
        profile: "ultra",
        maxFps: 240,
        intensity: 0.6,
        reducedMotion: false,
        light: false,
      }),
      { width: 1, height: 1 } as HTMLCanvasElement,
    );
    settleProbe(raf);
    engine.setRegions([region(1)], 1);
    fxDraw.mockClear();
    raf.tick(1000 / 240, 240); // one second at the 240 Hz target
    expect(fxDraw.mock.calls.length).toBeGreaterThanOrEqual(50);
    expect(fxDraw.mock.calls.length).toBeLessThanOrEqual(61);
  } finally {
    engine.destroy();
  }
});

it("draws the effects overlay only while regions exist, then clears it once", async () => {
  const raf = installRaf();
  const canvas = { width: 1, height: 1 } as HTMLCanvasElement;
  const fxCanvas = { width: 1, height: 1 } as HTMLCanvasElement;
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  const config = rendererConfig({
    profile: "ultra",
    intensity: 0.6,
    reducedMotion: false,
    light: false,
  });
  try {
    await engine.init(canvas, { width: 1000, height: 800 }, config, fxCanvas);
    expect(fxCanvas).toMatchObject({ width: 1000, height: 800 }); // full resolution, not the profile scale
    settleProbe(raf);
    raf.tick(1000 / 240, 10);
    expect(fxDraw).not.toHaveBeenCalled(); // nothing registered: the pass is skipped entirely

    engine.setRegions([region(7)], 2);
    raf.tick(1000 / 240, 4);
    const params = fxDraw.mock.lastCall?.[0];
    expect(params.regions).toHaveLength(1);
    expect(params.regions[0]).toMatchObject({ kind: "rim", x: 100, width: 400, radius: 24 });
    expect(params.unit).toBe(2);
    expect(params.regions[0].level).toBeGreaterThan(0); // fading in
    expect(params.regions[0].level).toBeLessThan(1);

    raf.tick(1000 / 240, 240);
    expect(fxDraw.mock.lastCall?.[0].regions[0].level).toBeGreaterThan(0.99);

    engine.setRegions([], 2);
    fxDraw.mockClear();
    raf.tick(1000 / 240, 10);
    expect(fxDraw).toHaveBeenCalledTimes(1); // one empty frame wipes the overlay
    expect(fxDraw.mock.lastCall?.[0].regions).toHaveLength(0);
  } finally {
    engine.destroy();
  }
});

it("scales overlay regions with the overlay resolution and keeps at most eight", async () => {
  const raf = installRaf();
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  const config = rendererConfig({
    profile: "ultra",
    intensity: 0.6,
    reducedMotion: false,
    light: false,
  });
  const fxCanvas = { width: 1, height: 1 } as HTMLCanvasElement;
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 1000, height: 800 },
      config,
      fxCanvas,
    );
    settleProbe(raf, 120);
    raf.tick(1000 / 120, 400); // establish a healthy 120 Hz baseline
    // The display cadence then collapses; every step down is reported until the overlay follows.
    for (let i = 0; i < 20 && fxCanvas.width === 1000; i++) raf.tick(25, 90);
    expect(fxCanvas.width).toBe(750);
    engine.setRegions(
      Array.from({ length: 12 }, (_, i) => region(i + 1)),
      1,
    );
    raf.tick(25, 2);
    const params = fxDraw.mock.lastCall?.[0];
    expect(params.regions).toHaveLength(8);
    expect(params.regions[0]).toMatchObject({ x: 75, width: 300, radius: 18 });
  } finally {
    engine.destroy();
  }
});

it("draws overlay regions statically under reduced motion, at full strength", async () => {
  vi.stubGlobal("requestAnimationFrame", () => 1);
  vi.stubGlobal("cancelAnimationFrame", () => {});
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  await engine.init(
    { width: 1, height: 1 } as HTMLCanvasElement,
    { width: 100, height: 100 },
    rendererConfig({ profile: "balanced", intensity: 0.6, reducedMotion: true, light: false }),
    { width: 1, height: 1 } as HTMLCanvasElement,
  );
  engine.setRegions([region(1, 0.8)], 1);
  expect(fxDraw.mock.lastCall?.[0].regions[0].level).toBe(0.8);
  engine.destroy();
});

it("eases the pointer in and out, and ignores it under reduced motion", async () => {
  const raf = installRaf();
  const config = (reducedMotion: boolean) =>
    rendererConfig({ profile: "ultra", intensity: 0.6, reducedMotion, light: false });
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 100, height: 100 },
      config(false),
    );
    expect(draw.mock.lastCall?.[0].pointer.strength).toBe(0);
    engine.setPointer({ x: 0.2, y: 0.7, active: true });
    settleProbe(raf);
    raf.tick(1000 / 240, 240);
    const active = draw.mock.lastCall?.[0].pointer;
    expect(active.strength).toBeGreaterThan(0.9);
    expect(active.x).toBeCloseTo(0.2, 1);
    expect(active.y).toBeCloseTo(0.7, 1);
    engine.setPointer({ x: 0.2, y: 0.7, active: false });
    raf.tick(1000 / 240, 480);
    expect(draw.mock.lastCall?.[0].pointer.strength).toBeLessThan(0.05);
    engine.setPointer({ x: 0.9, y: 0.9, active: true });
    engine.setConfig(config(true));
    expect(draw.mock.lastCall?.[0].pointer.strength).toBe(0);
  } finally {
    engine.destroy();
  }
});

it("passes the theme palette to both passes", async () => {
  const raf = installRaf();
  const palette = [
    [1, 0, 0],
    [0, 1, 0],
    [0, 0, 1],
  ] as const;
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 100, height: 100 },
      rendererConfig({
        profile: "ultra",
        intensity: 0.6,
        reducedMotion: false,
        light: false,
        palette,
      }),
      { width: 1, height: 1 } as HTMLCanvasElement,
    );
    settleProbe(raf);
    engine.setRegions([region(1)], 1);
    raf.tick(1000 / 240, 2);
    expect(draw.mock.lastCall?.[0].palette).toEqual(palette);
    expect(fxDraw.mock.lastCall?.[0].palette).toEqual(palette);
  } finally {
    engine.destroy();
  }
});

it("eases a tool effect in, swaps it only after fading out, and passes the accent's look", async () => {
  const raf = installRaf();
  const look = { curtain: 0.3, rain: 1 };
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  try {
    await engine.init(
      { width: 1, height: 1 } as HTMLCanvasElement,
      { width: 100, height: 100 },
      rendererConfig({
        profile: "ultra",
        intensity: 0.6,
        reducedMotion: false,
        light: false,
        look,
      }),
    );
    settleProbe(raf);
    expect(draw.mock.lastCall?.[0]).toMatchObject({ effect: 0, effectAmount: 0, look });

    engine.setActivity("web");
    raf.tick(1000 / 240, 4);
    const fading = draw.mock.lastCall?.[0];
    expect(fading.effect).toBe(1);
    expect(fading.effectAmount).toBeGreaterThan(0);
    expect(fading.effectAmount).toBeLessThan(0.2);
    raf.tick(1000 / 240, 720);
    expect(draw.mock.lastCall?.[0].effectAmount).toBeGreaterThan(0.95);

    engine.setActivity("compute");
    raf.tick(1000 / 240, 4);
    expect(draw.mock.lastCall?.[0].effect).toBe(1); // the sonar fades out first
    raf.tick(1000 / 240, 720);
    expect(draw.mock.lastCall?.[0]).toMatchObject({ effect: 3 });
  } finally {
    engine.destroy();
  }
});

it("draws no tool effect under reduced motion", async () => {
  vi.stubGlobal("requestAnimationFrame", () => 1);
  vi.stubGlobal("cancelAnimationFrame", () => {});
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  await engine.init(
    { width: 1, height: 1 } as HTMLCanvasElement,
    { width: 100, height: 100 },
    rendererConfig({ profile: "balanced", intensity: 0.6, reducedMotion: true, light: false }),
  );
  engine.setActivity("web");
  expect(draw.mock.lastCall?.[0]).toMatchObject({ effect: 0, effectAmount: 0 });
  engine.destroy();
});

it("resolves quietly, without touching the canvas, when destroyed while the GPU is still starting", async () => {
  vi.stubGlobal("requestAnimationFrame", () => 1);
  vi.stubGlobal("cancelAnimationFrame", () => {});
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  const started = engine.init(
    { width: 1, height: 1 } as HTMLCanvasElement,
    { width: 100, height: 100 },
    rendererConfig({ profile: "balanced", intensity: 0.6, reducedMotion: false, light: false }),
    { width: 1, height: 1 } as HTMLCanvasElement,
  );
  engine.destroy(); // the controller was torn down before the adapter answered
  await expect(started).resolves.toBeDefined();
  // Renderer setup was never attempted, so the (cleared) canvases were never read.
  expect(auroraCreate).not.toHaveBeenCalled();
  expect(draw).not.toHaveBeenCalled();
});
