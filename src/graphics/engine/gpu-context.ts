/**
 * The one GPU device shared by every render pass (the aurora background and the interface-effects
 * overlay). Asking for a single low-power device keeps the whole feature to one adapter, one
 * device-lost signal and one recovery path.
 */
export class GpuContext {
  readonly adapterName: string;
  readonly format: GPUTextureFormat;
  /** Resolves when the device is lost (including by `destroy`, with reason "destroyed"). */
  readonly lost: Promise<GPUDeviceLostInfo>;

  private constructor(
    readonly device: GPUDevice,
    format: GPUTextureFormat,
    adapterName: string,
  ) {
    this.format = format;
    this.adapterName = adapterName;
    this.lost = device.lost;
  }

  static async create(): Promise<GpuContext> {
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
    return new GpuContext(device, gpu.getPreferredCanvasFormat(), adapterName);
  }

  /** Configure a canvas for premultiplied-alpha output from this device. */
  configure(canvas: { getContext(id: "webgpu"): GPUCanvasContext | null }): GPUCanvasContext {
    const context = canvas.getContext("webgpu");
    if (!context) throw new Error("The canvas could not create a WebGPU context.");
    context.configure({ device: this.device, format: this.format, alphaMode: "premultiplied" });
    return context;
  }

  /** Compile a WGSL module and a full-screen render pipeline, surfacing compile errors early. */
  async fullScreenPipeline(label: string, code: string): Promise<GPURenderPipeline> {
    const module = this.device.createShaderModule({ label, code });
    const compilation = await module.getCompilationInfo();
    const errors = compilation.messages.filter((m) => m.type === "error");
    if (errors.length > 0) {
      throw new Error(
        `Shader compilation failed (${label}): ${errors
          .map((e) => `${e.lineNum}:${e.linePos} ${e.message}`)
          .join("; ")}`,
      );
    }
    return this.device.createRenderPipelineAsync({
      label,
      layout: "auto",
      vertex: { module, entryPoint: "vs" },
      fragment: {
        module,
        entryPoint: "fs",
        targets: [
          {
            format: this.format,
            // The passes write premultiplied colour; overlapping regions add up.
            blend: {
              color: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
              alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
            },
          },
        ],
      },
      primitive: { topology: "triangle-list" },
    });
  }

  destroy(): void {
    this.device.destroy();
  }
}
