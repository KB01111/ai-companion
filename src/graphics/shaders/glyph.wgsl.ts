/**
 * Glyph rain: columns of falling katakana and digits on a transparent canvas, drawn behind the
 * content. Adapted from Canvas UI's Glyph Rain; only the rain is kept (the experimental page
 * relighting is not), so panes stay fully readable and the rain shows at the edges and between
 * surfaces. Output is premultiplied alpha.
 *
 * The rain is a current rather than a curtain: the field bends on a slow, height-dependent sway,
 * its colour drifts across the accent's aurora trio, and it answers what the assistant is doing
 * (a state tint, a thinking breath, and per-tool effects). Behind the reading column it calms to a
 * whisper so text never sits on bright glyphs.
 *
 * Depth comes from three cues on top of size: a soft, out-of-focus near layer that falls faster
 * and bends further, a crisp middle layer, and (on fast GPUs) a dim far layer that leans toward
 * the deep end of the trio. Each glyph slowly swaps to another character, every falling head
 * carries a small bloom, and the trail cools from the head colour toward aurora-3 as it ages.
 *
 * Uniform layout (10 × vec4f; 160 bytes):
 *   a     = (canvas.x, canvas.y, time, cellPx)       cellPx = front-layer glyph size in pixels
 *   b     = (glyphCount, atlasGrid, speed, density)   speed = screen heights per second
 *   c     = (trail, glow, layers, stir)
 *   color = (aurora-1 rgb, opacity)
 *   head  = (aurora-2 rgb, sway)                      sway = 0..1 strength of the bend
 *   tail  = (aurora-3 rgb, colourFlow)                colourFlow = 0..1 how far colour drifts
 *   tint  = (state tint rgb, tintAmount)
 *   fx    = (effectId, effectAmount, pulse, calm)     effect ids match ACTIVITY_INDEX
 *   calm  = (x0, y0, x1, y1)                          the reading column, device pixels
 *   look  = (light, mutation rate, 0, 0)               light = 1 on a light page
 * Bindings: 1 = glyph atlas (alpha), 2 = sampler, 3 = wake (per column: push, excitement).
 */
export const GLYPH_WGSL = /* wgsl */ `
struct Params {
  a: vec4f,
  b: vec4f,
  c: vec4f,
  color: vec4f,
  head: vec4f,
  tail: vec4f,
  tint: vec4f,
  fx: vec4f,
  calm: vec4f,
  look: vec4f,
};

@group(0) @binding(0) var<uniform> u: Params;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlasSampler: sampler;
@group(0) @binding(3) var<storage, read> wake: array<vec2f>;

struct VsOut {
  @builtin(position) pos: vec4f,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VsOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var o: VsOut;
  o.pos = vec4f(corners[i], 0.0, 1.0);
  return o;
}

fn hash11(x: f32) -> f32 {
  var p = fract(x * 0.1031);
  p *= p + 33.33;
  p *= p + p;
  return fract(p);
}

fn hash21(p: vec2f) -> f32 {
  var q = fract(vec3f(p.x, p.y, p.x) * 0.1031);
  q += dot(q, q.yzx + 33.33);
  return fract((q.x + q.y) * q.z);
}

/**
 * One glyph cell. Each cell swaps to another character every few seconds, at its own moment, so
 * the columns shimmer without flicker; \`blur\` raises the mip level to defocus a layer.
 */
fn glyphMask(px: vec2f, cell: f32, seed: f32, time: f32, blur: f32) -> f32 {
  let id = floor(px / cell);
  var f = fract(px / cell);
  f = f * 0.74 + 0.13;
  f.x = 1.0 - f.x;
  let own = hash21(id * 1.71 + vec2f(seed, 0.0));
  let tick = floor(time * u.look.y * (0.4 + own * 1.2) + own * 23.0);
  // Step through the charset by the golden ratio from the cell's own hash: every tick lands on a
  // different glyph without a second hash per sample.
  let idx = floor(fract(own * 91.7 + tick * 0.618034) * u.b.x);
  let grid = u.b.y;
  let auv = (vec2f(idx % grid, floor(idx / grid)) + f) / grid;
  // Explicit level: the loop below skips drops, so implicit derivatives are not allowed here.
  let lod = max(0.0, log2(64.0 / max(cell, 1.0))) + blur;
  return textureSampleLevel(atlas, atlasSampler, auv, lod).r;
}

/**
 * The horizontal bend of the current at height yn (0 bottom .. 1 top), in pixels. It depends on
 * height and time only, so neighbouring columns bend together and the field never tears.
 */
fn swayAt(yn: f32, time: f32, cell: f32, seed: f32) -> f32 {
  let s = u.head.w;
  if (s <= 0.0) { return 0.0; }
  let slow = sin(yn * 2.4 + time * 0.13 + seed);
  let ripple = sin(yn * 6.3 - time * 0.23 + seed * 1.7) * 0.35;
  return (slow + ripple) * cell * 1.6 * s;
}

/** exp(-x²); WGSL pow() is undefined for a negative base. */
fn gauss(x: f32) -> f32 {
  return exp(-x * x);
}

/** How bright the active tool effect makes this pixel, 0 when none. */
fn activityBoost(frag: vec2f, res: vec2f, yn: f32, time: f32) -> f32 {
  let id = u.fx.x;
  let amount = u.fx.y;
  if (amount <= 0.001) { return 0.0; }
  let aspect = res.x / max(res.y, 1.0);
  if (id < 1.5) {
    // web: sonar rings rolling out from just below the middle, rippling through the rain.
    let p = vec2f(frag.x / res.x * aspect, yn);
    let d = distance(p, vec2f(0.5 * aspect, 0.38));
    let ring = fract(time * 0.24);
    let r = ring * 1.4;
    let band = gauss((d - r) / 0.045) * (1.0 - ring);
    let r2 = fract(time * 0.24 + 0.5) * 1.4;
    let band2 = gauss((d - r2) / 0.045) * (0.5 - fract(time * 0.24 + 0.5) * 0.5);
    return (band + band2) * 2.2 * amount;
  }
  if (id < 2.5) {
    // scan: a band of light sweeps down the window, lighting the glyphs it crosses.
    let pos = 1.0 - fract(time * 0.12);
    return gauss((yn - pos) / 0.07) * 1.8 * amount;
  }
  if (id < 3.5) {
    // compute: the whole field quickens and brightens; density is raised separately.
    return 0.35 * amount;
  }
  // image: a slow bloom that swells and fades.
  return (0.25 + 0.25 * sin(time * 0.9)) * amount;
}

@fragment
fn fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
  let res = u.a.xy;
  let time = u.a.z;
  let yn = 1.0 - frag.y / res.y;
  let layers = u.c.z;
  let stir = u.c.w;
  let wakeCount = f32(arrayLength(&wake));
  // compute packs the columns more densely while it runs.
  let isCompute = step(2.5, u.fx.x) * step(u.fx.x, 3.5);
  let density = min(1.0, u.b.w * (1.0 + isCompute * u.fx.y * 1.6));

  // 0: the crisp middle layer. 1: a larger, defocused near layer that falls faster and bends
  // further. 2: a small, dim far layer (only when the tuner allows three layers).
  var scales = array<f32, 3>(1.0, 1.6, 0.72);
  var weights = array<f32, 3>(0.82, 0.26, 0.24);
  var seeds = array<f32, 3>(0.0, 19.7, 41.3);
  var depth = array<f32, 3>(1.0, 1.2, 0.7);
  var blur = array<f32, 3>(0.0, 1.5, 0.35);

  var g = 0.0;
  var headG = 0.0;
  // Brightness-weighted age along the trail (0 at the head, 1 far up it), and how much of the
  // light comes from the far layer; both steer the colour below.
  var ageG = 0.0;
  var farG = 0.0;
  for (var l = 0; l < 3; l++) {
    if (f32(l) >= layers) { break; }
    let cell = u.a.w * scales[l];
    // Near layers bend further and fall faster than far ones (parallax).
    let bend = swayAt(yn, time, u.a.w, seeds[l]) * depth[l];
    let px = vec2f(frag.x + bend, frag.y);
    let col = floor(px.x / cell);
    let variance = mix(0.35, 1.0, hash11(col * 0.37 + seeds[l] + 3.1));
    let sp = u.b.z * mix(1.0, variance, 0.5) * 0.5 * depth[l];
    let off = hash11(col * 1.713 + seeds[l]) * 9.0;
    var wk = vec2f(0.0);
    if (stir > 0.0) {
      let wi = clamp(floor((col + 0.5) * cell / res.x * wakeCount), 0.0, wakeCount - 1.0);
      wk = wake[u32(wi)];
    }
    let t = time * sp + off + sp * wk.x;
    let phase = fract(yn + t);
    let cyc = floor(yn + t);
    let gate = step(hash21(vec2f(col, cyc) + seeds[l]), density);
    let exc = stir * wk.y;
    // A soft bloom around the falling head, centred on its column, so each drop reads as a
    // point of light rather than just a brighter glyph. Distance in cells to the centre of the
    // head glyph, which sits half a cell above phase 0; just below the head the phase has wrapped
    // to near 1. Only pixels within a few cells of a head pay for it.
    let span = res.y / cell;
    let pc = phase * span - 0.5;
    let toHead = min(abs(pc), span - pc);
    if (toHead < 2.5) {
      // Below the head the phase belongs to the previous cycle, so ask the head's own cycle
      // whether it is falling.
      let headCyc = cyc + select(0.0, 1.0, phase > 0.5);
      let headGate = select(step(hash21(vec2f(col, headCyc) + seeds[l]), density), gate, headCyc == cyc);
      let across = (fract(px.x / cell) - 0.5) / 0.38;
      let bloom = exp(-toHead * toHead * 1.1 - across * across) * weights[l] * u.c.y * 0.2
                * (1.0 + exc) * headGate;
      headG += bloom;
      g += bloom * 0.6;
    }
    if (gate < 0.5) { continue; }
    let b = clamp(u.c.x / (phase * 22.0), 0.0, 1.3) - 0.04;
    if (b <= 0.0) { continue; }
    let m = glyphMask(px, cell, seeds[l] + cyc * 0.173, time, blur[l]);
    let head = 1.0 - smoothstep(0.0, cell / res.y * 1.2, phase);
    let lit = m * b * weights[l] * (1.0 + head * u.c.y * 1.4) * (1.0 + exc * 1.6);
    g += lit;
    ageG += lit * smoothstep(0.0, 0.35, phase);
    farG += lit * step(1.5, f32(l));
    headG += m * head * weights[l] * u.c.y * (1.0 + exc * 1.1);
  }
  g = max(g, 0.0);
  let age = ageG / max(g, 1e-4);

  // The colour current: the trail drifts from aurora-1 toward aurora-3 across the window, and
  // cools toward aurora-3 as it ages; the far layer sits deeper in that colour.
  let light = u.look.x;
  let xn = frag.x / res.x;
  let drift = 0.5 + 0.5 * sin(xn * 3.4 + yn * 1.3 + time * 0.05);
  var trail = mix(u.color.rgb, u.tail.rgb, drift * u.tail.w);
  trail = mix(trail, u.tail.rgb, clamp(age * 0.55 + farG / max(g, 1e-4) * 0.5, 0.0, 1.0));
  trail = mix(trail, u.tint.rgb, u.tint.w);
  // On a light page pale ice vanishes: heads take the deep accent and the trail darkens and
  // saturates, so the rain still reads as colour rather than grey.
  let headColor = mix(mix(u.head.rgb, vec3f(1.0), 0.35), u.color.rgb * 0.85, light);
  trail = mix(trail, trail * trail * 0.9, light * 0.65);
  let boost = activityBoost(frag.xy, res, yn, time);
  let rain = mix(trail, headColor, clamp(headG + boost * 0.35, 0.0, 1.0));

  // Thinking breathes; tools add light where their effect passes.
  let breath = 1.0 + u.fx.z * 0.22 * sin(time * 1.3);
  // Behind the reading column the rain settles to a whisper, feathered at the edges.
  let feather = u.a.w * 3.0;
  let d = max(max(u.calm.x - frag.x, frag.x - u.calm.z), max(u.calm.y - frag.y, frag.y - u.calm.w));
  let inside = 1.0 - smoothstep(-feather, feather, d);
  let calm = 1.0 - inside * u.fx.w;

  let edge = smoothstep(0.12, 0.48, abs(xn - 0.5));
  let a = clamp(g * breath * (1.0 + boost), 0.0, 1.0) * u.color.w * calm * mix(0.55, 1.0, edge);
  return vec4f(rain * a, a);
}
`;
