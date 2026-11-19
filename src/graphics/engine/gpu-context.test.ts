import { afterEach, describe, expect, it, vi } from "vitest";

import { GpuContext } from "./gpu-context";

function installGpu(gpu: unknown): void {
  Object.defineProperty(globalThis.navigator, "gpu", { configurable: true, value: gpu });
}

function fakeAdapter(overrides: Record<string, unknown> = {}) {
  const device = { lost: new Promise(() => {}), destroy: vi.fn() };
  return {
    info: { vendor: "NVIDIA", architecture: "Ada", description: "RTX 4070" },
    isFallbackAdapter: false,
    requestDevice: vi.fn().mockResolvedValue(device),
    ...overrides,
  };
}

afterEach(() => {
  Reflect.deleteProperty(globalThis.navigator, "gpu");
  Reflect.deleteProperty(globalThis, "GPUTextureUsage");
  vi.restoreAllMocks();
});

describe("GpuContext", () => {
  it("asks for the high-performance adapter instead of pinning the integrated GPU", async () => {
    const requestAdapter = vi.fn().mockResolvedValue(fakeAdapter());
    installGpu({ requestAdapter, getPreferredCanvasFormat: () => "bgra8unorm" });

    const gpu = await GpuContext.create();

    // A full-screen shader at 120/240 FPS must not be scheduled on the low-power GPU that also
    // drives the display: it competes with the compositor and the UI stutters.
    expect(requestAdapter).toHaveBeenCalledWith({ powerPreference: "high-performance" });
    expect(gpu.adapterName).toBe("NVIDIA Ada RTX 4070");
    expect(gpu.format).toBe("bgra8unorm");
    gpu.destroy();
  });

  it("fails with a clear reason when no adapter exists", async () => {
    installGpu({
      requestAdapter: vi.fn().mockResolvedValue(null),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    await expect(GpuContext.create()).rejects.toThrow(/No suitable GPU adapter/);
  });

  it("refuses a software adapter rather than making the UI share the CPU", async () => {
    installGpu({
      requestAdapter: vi.fn().mockResolvedValue(
        fakeAdapter({
          info: {
            vendor: "",
            architecture: "",
            description: "SwiftShader",
            isFallbackAdapter: true,
          },
        }),
      ),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    await expect(GpuContext.create()).rejects.toThrow(/software GPU adapter/);
  });

  it("configures every canvas for premultiplied blending without extra copy usage", async () => {
    installGpu({
      requestAdapter: vi.fn().mockResolvedValue(fakeAdapter()),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    Object.defineProperty(globalThis, "GPUTextureUsage", {
      configurable: true,
      value: { RENDER_ATTACHMENT: 0x10 },
    });
    const gpu = await GpuContext.create();
    const configure = vi.fn();
    const context = gpu.configure({
      getContext: () => ({ configure }) as unknown as GPUCanvasContext,
    });

    expect(context).toBeDefined();
    expect(configure).toHaveBeenCalledWith({
      device: gpu.device,
      format: "bgra8unorm",
      alphaMode: "premultiplied",
      usage: 0x10,
    });
    gpu.destroy();
  });
});
