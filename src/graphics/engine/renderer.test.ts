import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { DEFAULT_PALETTE } from "../../lib/color";
import type { GpuContext } from "./gpu-context";
import { AuroraRenderer, type DrawParams } from "./renderer";

beforeAll(() => {
  Object.defineProperty(globalThis, "GPUBufferUsage", {
    configurable: true,
    value: { UNIFORM: 0x40, COPY_DST: 0x8 },
  });
});
afterAll(() => Reflect.deleteProperty(globalThis, "GPUBufferUsage"));

/** A device that records the uniform buffer each draw writes, without a real GPU. */
function harness() {
  const writes: Float32Array[] = [];
  const device = {
    createBuffer: () => ({ destroy() {} }),
    createBindGroup: () => ({}),
    queue: {
      writeBuffer: (_buffer: unknown, _offset: number, data: Float32Array) => {
        writes.push(new Float32Array(data));
      },
      submit: () => {},
    },
    createCommandEncoder: () => ({
      beginRenderPass: () => ({
        setPipeline() {},
        setBindGroup() {},
        draw() {},
        end() {},
      }),
      finish: () => ({}),
    }),
  };
  const context = { getCurrentTexture: () => ({ createView: () => ({}) }) };
  const gpu = {
    device,
    configure: () => context,
    fullScreenPipeline: async () => ({ getBindGroupLayout: () => ({}) }),
  } as unknown as GpuContext;
  return { gpu, writes };
}

const params: DrawParams = {
  width: 100,
  height: 100,
  phase: 0,
  intensity: 0.6,
  flow: 0.5,
  pulse: 0,
  particles: 0.5,
  tint: [0, 0, 0],
  tintAmount: 0,
  light: false,
  octaves: 4,
  palette: DEFAULT_PALETTE,
  pointer: { x: 0.5, y: 0.5, strength: 0 },
  time: 0,
  bubblePhase: 0,
  bubbleLayers: 1,
  effect: 0,
  effectAmount: 0,
  look: { curtain: 0.42, bubbles: 1 },
  swarm: { write() {} },
};

describe("AuroraRenderer uniforms", () => {
  it("passes one noise octave through, so the lowest quality level is reachable", async () => {
    const { gpu, writes } = harness();
    const renderer = await AuroraRenderer.create(gpu, {
      width: 10,
      height: 10,
      getContext: () => null,
    });
    try {
      renderer.draw({ ...params, octaves: 1 });
      expect(writes[0]?.[12]).toBe(1);
      renderer.draw({ ...params, octaves: 2 });
      expect(writes[1]?.[12]).toBe(2);
      // The shader's loop is sized for four; never ask for more.
      renderer.draw({ ...params, octaves: 7 });
      expect(writes[2]?.[12]).toBe(4);
      renderer.draw({ ...params, octaves: 0 });
      expect(writes[3]?.[12]).toBe(1);
    } finally {
      renderer.destroy();
    }
  });
});
