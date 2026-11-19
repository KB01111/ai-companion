import type { BackgroundLook, CanvasLike, Palette } from "../protocol";
import { AURORA_WGSL } from "../shaders/aurora.wgsl";

import type { GpuContext } from "./gpu-context";
import { SWARM_FLOATS } from "./swarm";

export interface DrawParams {
  width: number;
  height: number;
  phase: number;
  intensity: number;
  flow: number;
  pulse: number;
  particles: number;
  tint: readonly [number, number, number];
  tintAmount: number;
  light: boolean;
  /** Noise octaves per fbm call (2 to 4): the main per-pixel cost, lowered by auto-tuning. */
  octaves: number;
  palette: Palette;
  /** Pointer position in 0..1 window uv (y down) and how strongly it currently acts (0..1). */
  pointer: { x: number; y: number; strength: number };
  /** Wall-clock seconds, for effects that must not speed up or slow down with the agent state. */
  time: number;
  /** The dots' own accumulated drift phase. */
  bubblePhase: number;
  /** Depth layers of dots (1 to 3), lowered by auto-tuning. */
  bubbleLayers: number;
  /** Tool-specific effect id (ACTIVITY_INDEX) and how strongly it is drawn (0..1). */
  effect: number;
  effectAmount: number;
  /** The accent's curtain and dot strength. */
  look: BackgroundLook;
  /** The dot swarm's balls, magnet and stolen dots (engine/swarm.ts). */
  swarm: { write(u: Float32Array, bits: Uint32Array, offset: number): void };
}

const BASE_FLOATS = 32;
const UNIFORM_FLOATS = BASE_FLOATS + SWARM_FLOATS;

/**
 * Owns the GPU objects for the aurora pass. Everything expensive (shader module, pipeline,
 * uniform buffer, bind group) is created once; a frame writes about a kilobyte of uniforms and records one draw call,
 * with no per-frame JavaScript allocations beyond what WebGPU itself requires.
 */
export class AuroraRenderer {
  private readonly uniforms = new Float32Array(UNIFORM_FLOATS);
  /** The same bytes as unsigned words, for the swarm's bit mask. */
  private readonly uniformBits = new Uint32Array(this.uniforms.buffer);

  private constructor(
    private readonly device: GPUDevice,
    private readonly context: GPUCanvasContext,
    private readonly pipeline: GPURenderPipeline,
    private readonly uniformBuffer: GPUBuffer,
    private readonly bindGroup: GPUBindGroup,
  ) {}

  static async create(gpu: GpuContext, canvas: CanvasLike): Promise<AuroraRenderer> {
    const context = gpu.configure(canvas);
    const pipeline = await gpu.fullScreenPipeline("aurora", AURORA_WGSL);
    const uniformBuffer = gpu.device.createBuffer({
      label: "aurora-params",
      size: UNIFORM_FLOATS * 4,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    });
    const bindGroup = gpu.device.createBindGroup({
      layout: pipeline.getBindGroupLayout(0),
      entries: [{ binding: 0, resource: { buffer: uniformBuffer } }],
    });
    return new AuroraRenderer(gpu.device, context, pipeline, uniformBuffer, bindGroup);
  }

  /**
   * Record this pass. When the engine shares one `encoder` across every pass it submits them
   * together, so all layers land in the same frame; standalone callers (tests, tools) may omit it
   * and the pass submits itself.
   */
  draw(p: DrawParams, sharedEncoder?: GPUCommandEncoder): void {
    const u = this.uniforms;
    u[0] = p.width;
    u[1] = p.height;
    u[2] = p.phase;
    u[3] = p.intensity;
    u[4] = p.flow;
    u[5] = p.pulse;
    u[6] = p.particles;
    u[7] = p.tintAmount;
    u[8] = p.tint[0];
    u[9] = p.tint[1];
    u[10] = p.tint[2];
    u[11] = p.light ? 1 : 0;
    u[12] = Math.min(4, Math.max(2, Math.round(p.octaves)));
    u[13] = Math.min(3, Math.max(1, Math.round(p.bubbleLayers)));
    u[14] = p.effect;
    u[15] = p.effectAmount;
    u.set(p.palette[0], 16);
    u[19] = p.look.curtain;
    u.set(p.palette[1], 20);
    u[23] = p.look.bubbles;
    u.set(p.palette[2], 24);
    u[27] = p.bubblePhase;
    u[28] = p.pointer.x;
    u[29] = p.pointer.y;
    u[30] = p.pointer.strength;
    u[31] = p.time;
    p.swarm.write(u, this.uniformBits, BASE_FLOATS);
    this.device.queue.writeBuffer(this.uniformBuffer, 0, u);

    const encoder = sharedEncoder ?? this.device.createCommandEncoder();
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
    pass.setPipeline(this.pipeline);
    pass.setBindGroup(0, this.bindGroup);
    pass.draw(3);
    pass.end();
    if (!sharedEncoder) this.device.queue.submit([encoder.finish()]);
  }

  destroy(): void {
    this.uniformBuffer.destroy();
  }
}
