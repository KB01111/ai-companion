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
