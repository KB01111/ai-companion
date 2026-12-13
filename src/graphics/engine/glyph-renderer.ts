import type { CanvasLike, Palette } from "../protocol";
import { GLYPH_WGSL } from "../shaders/glyph.wgsl";

import type { GpuContext } from "./gpu-context";

export interface GlyphDrawParams {
  width: number;
  height: number;
  /** Seconds of rain animation, already scaled by the agent state. */
  time: number;
  /** Canvas pixels per CSS pixel. */
  unit: number;
  palette: Palette;
  /** 0..1, how visible the rain is. */
  opacity: number;
  /**
   * 0..1, how much of the accent's rain to draw: it thins the columns and lightens them together,
   * so a preset that turns the artwork down gets a sparse drift rather than a dimmer full field.
   */
  rain: number;
  /** 0..1, how far the current bends the columns. */
  sway: number;
  /** 0..1, how far the trail colour drifts across the aurora trio. */
  colourFlow: number;
  /** The agent state's tint and how far the rain leans toward it. */
  tint: readonly [number, number, number];
  tintAmount: number;
  /** The running tool's effect (an ACTIVITY_INDEX value) and its eased strength. */
  effect: number;
  effectAmount: number;
  /** The thinking breath, 0..1. */
  pulse: number;
  /** The reading column in canvas pixels [x0, y0, x1, y1], and how far the rain calms there. */
  calmRect: readonly [number, number, number, number] | null;
  calm: number;
  /** A light page: the rain takes deeper, more saturated colours so it does not wash out. */
  light: boolean;
  /** Depth layers to draw (1 to 3), lowered by auto-tuning. */
  layers: number;
}

/** The look: glyph size in CSS pixels, fall speed in screen heights per second, and so on. */
const CELL_CSS = 15;
const SPEED = 0.13;
const DENSITY = 0.11;
const TRAIL = 0.65;
const GLOW = 1.3;
const STIR = 0.7;
const STIR_RADIUS_CSS = 260;
const SETTLE_SECONDS = 0.9;
/** How often (per second of rain time, before per-cell variation) a glyph swaps character. */
const MUTATION = 0.12;
const WAKE_RES = 256;
const UNIFORM_FLOATS = 40;
const ATLAS_CELL = 64;
const NO_RECT = [0, 0, 0, 0] as const;
const CHARSET = "ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝ0123456789Z*+-<>¦=:.";

/** Draws every glyph into an atlas with a full mip chain, so small glyphs stay clean. */
function buildAtlas(): { levels: OffscreenCanvas[]; count: number; grid: number } {
  const glyphs = Array.from(new Set(Array.from(CHARSET))).filter((g) => g.trim().length > 0);
  const grid = Math.ceil(Math.sqrt(glyphs.length));
  const size = grid * ATLAS_CELL;
  const base = new OffscreenCanvas(size, size);
  const ctx = base.getContext("2d");
  if (!ctx) throw new Error("The glyph atlas could not be drawn.");
  ctx.fillStyle = "#ffffff";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.font = `600 ${Math.round(ATLAS_CELL * 0.72)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  glyphs.forEach((glyph, i) => {
    ctx.fillText(glyph, ((i % grid) + 0.5) * ATLAS_CELL, (Math.floor(i / grid) + 0.5) * ATLAS_CELL);
  });
  const levels = [base];
  for (let s = size >> 1; s >= 1; s >>= 1) {
    const level = new OffscreenCanvas(s, s);
    const lctx = level.getContext("2d");
    if (!lctx) break;
    lctx.imageSmoothingQuality = "high";
    lctx.drawImage(levels[levels.length - 1] ?? base, 0, 0, s, s);
    levels.push(level);
  }
  return { levels, count: glyphs.length, grid };
}

/**
 * Owns the glyph-rain pass: its own canvas behind the content, one pipeline, an atlas texture and
 * a small storage buffer of per-column "wake" values that the pointer stirs up.
 */
export class GlyphRenderer {
  private readonly uniforms = new Float32Array(UNIFORM_FLOATS);
  /** Per column: [how far the rain has been pushed along, how excited it is]. */
  private readonly wakeField = new Float32Array(WAKE_RES * 2);
  private readonly wakeCharge = new Float32Array(WAKE_RES);
  private wakeLive = false;
  private wakeTouched = false;

  private constructor(
    private readonly device: GPUDevice,
    private readonly context: GPUCanvasContext,
    private readonly pipeline: GPURenderPipeline,
    private readonly uniformBuffer: GPUBuffer,
    private readonly wakeBuffer: GPUBuffer,
    private readonly atlas: GPUTexture,
    private readonly bindGroup: GPUBindGroup,
    private readonly glyphCount: number,
    private readonly glyphGrid: number,
  ) {}

  static async create(gpu: GpuContext, canvas: CanvasLike): Promise<GlyphRenderer> {
    const context = gpu.configure(canvas);
    const pipeline = await gpu.fullScreenPipeline("glyph-rain", GLYPH_WGSL);
    const { device } = gpu;

    const uniformBuffer = device.createBuffer({
      label: "glyph-params",
      size: UNIFORM_FLOATS * 4,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    });
    const wakeBuffer = device.createBuffer({
      label: "glyph-wake",
      size: WAKE_RES * 2 * 4,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
    });

    const { levels, count, grid } = buildAtlas();
    const atlas = device.createTexture({
      label: "glyph-atlas",
      size: [levels[0]?.width ?? 1, levels[0]?.height ?? 1],
      mipLevelCount: levels.length,
      format: "rgba8unorm",
      usage:
        GPUTextureUsage.TEXTURE_BINDING |
        GPUTextureUsage.COPY_DST |
        GPUTextureUsage.RENDER_ATTACHMENT,
    });
    levels.forEach((source, mipLevel) => {
      device.queue.copyExternalImageToTexture({ source }, { texture: atlas, mipLevel }, [
        source.width,
        source.height,
      ]);
    });

    const sampler = device.createSampler({
      magFilter: "linear",
      minFilter: "linear",
      mipmapFilter: "linear",
    });
    const bindGroup = device.createBindGroup({
      layout: pipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: uniformBuffer } },
        { binding: 1, resource: atlas.createView() },
        { binding: 2, resource: sampler },
        { binding: 3, resource: { buffer: wakeBuffer } },
      ],
    });
    return new GlyphRenderer(
      device,
      context,
      pipeline,
      uniformBuffer,
      wakeBuffer,
      atlas,
      bindGroup,
      count,
      grid,
    );
  }

  /**
   * Let the pointer stir the rain: columns near it fall faster and glow, then settle back.
   * `x` is 0..1 across the window; `strength` is the engine's smoothed pointer presence.
   */
  stepWake(dt: number, x: number, strength: number, widthCss: number, enabled: boolean): void {
    const decay = Math.exp(-dt / SETTLE_SECONDS);
    const span = Math.max(STIR_RADIUS_CSS / Math.max(widthCss, 1), 1 / WAKE_RES);
    const drive = enabled && strength > 0.05;
    let live = false;
    for (let i = 0; i < WAKE_RES; i++) {
      let charge = (this.wakeCharge[i] ?? 0) * decay;
      if (drive) {
        const d = Math.abs((i + 0.5) / WAKE_RES - x) / span;
        if (d < 1) {
          const t = 1 - d;
          charge = Math.max(charge, t * t * (3 - 2 * t) * Math.min(1, strength));
        }
      }
      if (charge < 1e-4) charge = 0;
      this.wakeCharge[i] = charge;
      if (charge > 0) {
        live = true;
        if (enabled) {
          this.wakeField[i * 2] = (this.wakeField[i * 2] ?? 0) + dt * STIR * 2.2 * charge;
          this.wakeTouched = true;
        }
      }
      this.wakeField[i * 2 + 1] = charge;
    }
    if (live || this.wakeLive) {
      this.wakeLive = live;
      this.device.queue.writeBuffer(this.wakeBuffer, 0, this.wakeField);
    }
  }

  draw(p: GlyphDrawParams, sharedEncoder?: GPUCommandEncoder): void {
    const u = this.uniforms;
    const rain = Math.min(1, Math.max(0, p.rain));
    u[0] = p.width;
    u[1] = p.height;
    u[2] = p.time;
    u[3] = CELL_CSS * p.unit;
    u[4] = this.glyphCount;
    u[5] = this.glyphGrid;
    u[6] = SPEED;
    // The accent's rain thins the columns; the glyphs themselves lighten with it below.
    u[7] = DENSITY * rain;
    u[8] = TRAIL;
    u[9] = GLOW;
    u[10] = Math.min(3, Math.max(1, Math.round(p.layers)));
    u[11] = this.wakeTouched ? STIR : 0;
    u.set(p.palette[0], 12);
    u[15] = p.opacity * rain;
    u.set(p.palette[1], 16);
    u[19] = p.sway;
    u.set(p.palette[2], 20);
    u[23] = p.colourFlow;
    u.set(p.tint, 24);
    u[27] = p.tintAmount;
    u[28] = p.effect;
    u[29] = p.effectAmount;
    u[30] = p.pulse;
    u[31] = p.calmRect ? p.calm : 0;
    u.set(p.calmRect ?? NO_RECT, 32);
    u[36] = p.light ? 1 : 0;
    u[37] = MUTATION;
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

  /**
   * Wipe the rain canvas. Used once when the accent turns the rain off entirely, so nothing of the
   * previous frame is left behind and the pass can then be skipped altogether.
   */
  clear(sharedEncoder?: GPUCommandEncoder): void {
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
    pass.end();
    if (!sharedEncoder) this.device.queue.submit([encoder.finish()]);
  }

  destroy(): void {
    this.uniformBuffer.destroy();
    this.wakeBuffer.destroy();
    this.atlas.destroy();
  }
}
