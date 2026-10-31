import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { GraphicsController } from "./controller";
import { rendererConfig, MAINS } from "./performance/profile";
import type { GraphicsStatus } from "./status";

const config = rendererConfig({
  profile: "balanced",
  power: MAINS,
  intensity: 0.6,
  reducedMotion: false,
  light: false,
});

function setGpu(gpu: unknown) {
  Object.defineProperty(navigator, "gpu", { value: gpu, configurable: true });
}

function harness() {
  const container = document.createElement("div");
  document.body.append(container);
  const statuses: Partial<GraphicsStatus>[] = [];
  const controller = new GraphicsController(container, config, (patch) => statuses.push(patch));
  const last = () => Object.assign({}, ...statuses) as Partial<GraphicsStatus>;
  return { container, controller, statuses, last };
}

beforeEach(() => {
  // jsdom has no canvas implementation; it must not log a "not implemented" error per call.
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

afterEach(() => {
  Reflect.deleteProperty(navigator, "gpu");
  document.body.replaceChildren();
});

describe("GraphicsController fallback", () => {
  it("falls back to the CSS background when WebGPU does not exist", async () => {
    const { controller, container, last } = harness();
    await controller.start();
    expect(last()).toMatchObject({
      mode: "css-fallback",
      webgpuAvailable: false,
      fps: 0,
      frameMs: 0,
    });
    expect(last().failure).toMatch(/WebGPU is not available/);
    expect(container.querySelector("canvas")).toBeNull();
    controller.destroy();
  });

  it("falls back, and says why, when there is no GPU adapter", async () => {
    setGpu({
      requestAdapter: vi.fn().mockResolvedValue(null),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    const { controller, container, last } = harness();
    await controller.start();
    expect(last()).toMatchObject({ mode: "css-fallback" });
    expect(last().failure).toMatch(/No suitable GPU adapter/);
    expect(container.querySelector("canvas")).toBeNull();
    controller.destroy();
  });

  it("falls back when the canvas cannot create a WebGPU context", async () => {
    const device = {
      destroy: vi.fn(),
      lost: new Promise(() => undefined),
      addEventListener: vi.fn(),
    };
    const adapter = {
      requestDevice: vi.fn().mockResolvedValue(device),
      info: { description: "Test GPU" },
    };
    setGpu({
      requestAdapter: vi.fn().mockResolvedValue(adapter),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    const { controller, container, last } = harness();
    await controller.start();
    expect(last()).toMatchObject({ mode: "css-fallback" });
    expect(last().failure).toMatch(/WebGPU context/);
    expect(container.querySelector("canvas")).toBeNull();
    controller.destroy();
  });

  it("reports that WebGPU is present when the failure is later in the pipeline", async () => {
    setGpu({
      requestAdapter: vi.fn().mockResolvedValue(null),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    const { controller, statuses } = harness();
    await controller.start();
    expect(statuses.some((s) => s.webgpuAvailable === true)).toBe(true);
    controller.destroy();
  });

  it("can be destroyed before, during and after a failed start without throwing", async () => {
    const { controller } = harness();
    controller.destroy();
    await expect(controller.start()).resolves.toBeUndefined();
    expect(() => controller.destroy()).not.toThrow();
    expect(() => controller.setVisual("tool")).not.toThrow();
    expect(() => controller.setSuspended(true)).not.toThrow();
    expect(() => controller.setConfig(config)).not.toThrow();
  });

  it("tracks suspension (the window is hidden) even with no renderer", async () => {
    const { controller, last } = harness();
    await controller.start();
    controller.setSuspended(true);
    expect(last().suspended).toBe(true);
    controller.setSuspended(false);
    expect(last().suspended).toBe(false);
    controller.destroy();
  });
});
