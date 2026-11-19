/**
 * The one GPU device shared by every render pass (the aurora background, the glyph rain and the
 * interface-effects overlay). Asking for a single device keeps the whole feature to one adapter,
 * one device-lost signal and one recovery path.
 *
 * The aurora is a heavy full-screen fragment shader that is expected to run at 120 or 240 FPS on a
 * high-refresh display, so it asks for the high-performance adapter. `powerPreference: "low-power"`
 * pins it to the integrated GPU, which also drives the display: the shader then competes with the
 * compositor for the same silicon and the whole UI stutters. Chromium still ignores the hint on
 * Windows (crbug.com/369219127); it applies elsewhere and will apply there once fixed. The
 * preference is a hint, so a machine with only one GPU still gets that GPU.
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

    const adapter = await gpu.requestAdapter({ powerPreference: "high-performance" });
    if (!adapter) throw new Error("No suitable GPU adapter was found.");
    // A software (CPU) adapter can draw the background, but it would consume the CPU the UI needs
    // and could never hold 120/240 FPS. The CSS backdrop is the better fallback.
    if (adapter.info?.isFallbackAdapter === true) {
      throw new Error("Only a software GPU adapter is available.");
    }
    const info = adapter.info;
    const adapterName =
      [info?.vendor, info?.architecture, info?.description].filter(Boolean).join(" ") ||
      "unknown adapter";

    const device = await adapter.requestDevice();
    return new GpuContext(device, gpu.getPreferredCanvasFormat(), adapterName);
  }

  /** Configure a canvas for premultiplied-alpha output from this device. */
  configure(canvas: { getContext(id: "webgpu"): GPUCanvasContext | null }): GPUCanvasContext {
    const context = canvas.getContext("webgpu");
    if (!context) throw new Error("The canvas could not create a WebGPU context.");
    context.configure({
      device: this.device,
      format: this.format,
      // Every pass draws over the page background, so its colour has to blend, not replace it.
      alphaMode: "premultiplied",
      // The default; stated so a future edit cannot silently ask for a copyable swap chain.
      usage: GPUTextureUsage.RENDER_ATTACHMENT,
    });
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
