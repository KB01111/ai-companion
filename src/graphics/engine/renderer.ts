import type { CanvasLike } from "../protocol";
import { AURORA_WGSL } from "../shaders/aurora.wgsl";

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
}

const UNIFORM_FLOATS = 16;

/**
 * Owns the GPU objects for the aurora pass. Everything expensive (adapter, device, shader module,
 * pipeline, uniform buffer, bind group) is created once; a frame writes 64 bytes and records one
 * draw call, with no per-frame JavaScript allocations beyond what WebGPU itself requires.
 */
export class AuroraRenderer {
  readonly adapterName: string;
  /** Resolves when the device is lost (including by `destroy`, with reason "destroyed"). */
  readonly lost: Promise<GPUDeviceLostInfo>;

  private readonly uniforms = new Float32Array(UNIFORM_FLOATS);

  private constructor(
    private readonly device: GPUDevice,
    private readonly context: GPUCanvasContext,
    private readonly pipeline: GPURenderPipeline,
    private readonly uniformBuffer: GPUBuffer,
    private readonly bindGroup: GPUBindGroup,
    adapterName: string,
  ) {
    this.adapterName = adapterName;
    this.lost = device.lost;
  }

  static async create(canvas: CanvasLike): Promise<AuroraRenderer> {
    const gpu = globalThis.navigator?.gpu;
    if (!gpu) throw new Error("WebGPU is not available in this WebView.");

    // The companion's animation is ambient: ask for the efficient GPU so it never wakes the
    // dedicated one. The browser and OS make the final choice.
    const adapter = await gpu.requestAdapter({ powerPreference: "low-power" });
    if (!adapter) throw new Error("No suitable GPU adapter was found.");
    const info = adapter.info;
    const adapterName =
      [info.vendor, info.architecture, info.description].filter(Boolean).join(" ") ||
      "unknown adapter";

    const device = await adapter.requestDevice();
    const context = canvas.getContext("webgpu");
    if (!context) {
      device.destroy();
      throw new Error("The canvas could not create a WebGPU context.");
    }
    const format = gpu.getPreferredCanvasFormat();
    context.configure({ device, format, alphaMode: "premultiplied" });

    const module = device.createShaderModule({ label: "aurora", code: AURORA_WGSL });
    const compilation = await module.getCompilationInfo();
    const errors = compilation.messages.filter((m) => m.type === "error");
    if (errors.length > 0) {
      device.destroy();
      throw new Error(
        `Shader compilation failed: ${errors.map((e) => `${e.lineNum}:${e.linePos} ${e.message}`).join("; ")}`,
      );
    }

    const pipeline = await device.createRenderPipelineAsync({
      label: "aurora",
      layout: "auto",
      vertex: { module, entryPoint: "vs" },
      fragment: { module, entryPoint: "fs", targets: [{ format }] },
      primitive: { topology: "triangle-list" },
    });
    const uniformBuffer = device.createBuffer({
      label: "aurora-params",
      size: UNIFORM_FLOATS * 4,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    });
    const bindGroup = device.createBindGroup({
      layout: pipeline.getBindGroupLayout(0),
      entries: [{ binding: 0, resource: { buffer: uniformBuffer } }],
    });

    return new AuroraRenderer(device, context, pipeline, uniformBuffer, bindGroup, adapterName);
  }

  draw(p: DrawParams): void {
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
    pass.setPipeline(this.pipeline);
    pass.setBindGroup(0, this.bindGroup);
    pass.draw(3);
    pass.end();
    this.device.queue.submit([encoder.finish()]);
  }

  destroy(): void {
    this.uniformBuffer.destroy();
    this.device.destroy();
  }
}
