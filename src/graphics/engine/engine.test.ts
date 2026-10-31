import { expect, it, vi } from "vitest";
const draw = vi.hoisted(() => vi.fn());
vi.mock("./renderer", () => ({
  AuroraRenderer: {
    create: async () => ({ draw, adapterName: "test", lost: new Promise(() => {}), destroy() {} }),
  },
}));
import { GraphicsEngine } from "./engine";
import { rendererConfig, MAINS } from "../performance/profile";
it("draws zero frames while suspended, including initialization, resize and config updates", async () => {
  const engine = new GraphicsEngine({ metrics() {}, failed() {} });
  const config = rendererConfig({
    profile: "balanced",
    power: MAINS,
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
