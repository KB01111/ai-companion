import {
  FX_KIND_INDEX,
  MAX_FX_REGIONS,
  type CanvasLike,
  type FxKind,
  type Palette,
} from "../protocol";
import { FX_WGSL } from "../shaders/fx.wgsl";

import type { GpuContext } from "./gpu-context";

/** A region in overlay-canvas pixels, with its eased strength. */
export interface FxDrawRegion {
  kind: FxKind;
  x: number;
  y: number;
  width: number;
  height: number;
  radius: number;
  level: number;
  /** Stable per-region value so two regions never animate in lockstep. */
  seed: number;
  clip?: { x: number; y: number; width: number; height: number };
}

export interface FxDrawParams {
  width: number;
  height: number;
  time: number;
  intensity: number;
  light: boolean;
  /** Overlay pixels per CSS pixel. */
  unit: number;
  tint: readonly [number, number, number];
  tintAmount: number;
  pulse: number;
  palette: Palette;
  regions: readonly FxDrawRegion[];
}

const HEADER_VEC4S = 6;
const UNIFORM_FLOATS = (HEADER_VEC4S + MAX_FX_REGIONS * 3) * 4;

/** Owns the overlay pass: one pipeline, one uniform buffer, one draw call per frame. */
export class FxRenderer {
  private readonly uniforms = new Float32Array(UNIFORM_FLOATS);

  private constructor(
    private readonly device: GPUDevice,
    private readonly context: GPUCanvasContext,
    private readonly pipeline: GPURenderPipeline,
    private readonly uniformBuffer: GPUBuffer,
    private readonly bindGroup: GPUBindGroup,
  ) {}

  static async create(gpu: GpuContext, canvas: CanvasLike): Promise<FxRenderer> {
    const context = gpu.configure(canvas);
    const pipeline = await gpu.fullScreenPipeline("fx", FX_WGSL);
    const uniformBuffer = gpu.device.createBuffer({
      label: "fx-params",
      size: UNIFORM_FLOATS * 4,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    });
    const bindGroup = gpu.device.createBindGroup({
      layout: pipeline.getBindGroupLayout(0),
      entries: [{ binding: 0, resource: { buffer: uniformBuffer } }],
    });
    return new FxRenderer(gpu.device, context, pipeline, uniformBuffer, bindGroup);
  }

  draw(p: FxDrawParams): void {
    const u = this.uniforms;
    const count = Math.min(p.regions.length, MAX_FX_REGIONS);
    u[0] = p.width;
    u[1] = p.height;
    u[2] = p.time;
    u[3] = p.intensity;
    u[4] = count;
    u[5] = p.light ? 1 : 0;
    u[6] = p.unit;
    u[7] = p.tintAmount;
    u[8] = p.tint[0];
    u[9] = p.tint[1];
    u[10] = p.tint[2];
    u[11] = p.pulse;
    u.set(p.palette[0], 12);
    u.set(p.palette[1], 16);
    u.set(p.palette[2], 20);
    for (const [i, r] of p.regions.slice(0, count).entries()) {
      const at = HEADER_VEC4S * 4 + i * 12;
      u[at] = r.x;
      u[at + 1] = r.y;
      u[at + 2] = r.width;
      u[at + 3] = r.height;
      u[at + 4] = FX_KIND_INDEX[r.kind];
      u[at + 5] = r.radius;
      u[at + 6] = r.level;
      u[at + 7] = r.seed;
      u[at + 8] = r.clip?.x ?? 0;
      u[at + 9] = r.clip?.y ?? 0;
      u[at + 10] = r.clip?.width ?? p.width;
      u[at + 11] = r.clip?.height ?? p.height;
    }
    this.device.queue.writeBuffer(this.uniformBuffer, 0, u);

    const encoder = this.device.createCommandEncoder();
    const pass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: this.context.getCurrentTexture().createView(),
          clearValue: { r: 0, g: 0, b: 0, a: 0 },
          loadOp: "clear",
          storeOp: "store",
        },
      ],
    });
    // With nothing to draw the clear alone leaves the overlay transparent.
    if (count > 0) {
      pass.setPipeline(this.pipeline);
      pass.setBindGroup(0, this.bindGroup);
      pass.draw(3);
    }
    pass.end();
    this.device.queue.submit([encoder.finish()]);
  }

  destroy(): void {
    this.uniformBuffer.destroy();
  }
}
