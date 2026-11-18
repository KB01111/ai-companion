/**
 * Glyph rain: columns of falling katakana and digits on a transparent canvas, drawn behind the
 * content. Adapted from Canvas UI's Glyph Rain; only the rain is kept (the experimental page
 * relighting is not), so panes stay fully readable and the rain shows at the edges and between
 * surfaces. Output is premultiplied alpha.
 *
 * Uniform layout (5 × vec4f; 80 bytes):
 *   a = (canvas.x, canvas.y, time, cellPx)             cellPx = front-layer glyph size in pixels
 *   b = (glyphCount, atlasGrid, speed, density)         speed = screen heights per second
 *   c = (trail, glow, layers, stir)
 *   color = (rain rgb, opacity), head = (head rgb, reserved)
 * Bindings: 1 = glyph atlas (alpha), 2 = sampler, 3 = wake (per column: push, excitement).
 */
export const GLYPH_WGSL = /* wgsl */ `
struct Params {
  a: vec4f,
  b: vec4f,
  c: vec4f,
  color: vec4f,
  head: vec4f,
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

fn glyphMask(px: vec2f, cell: f32, seed: f32) -> f32 {
  let id = floor(px / cell);
  var f = fract(px / cell);
  f = f * 0.74 + 0.13;
  f.x = 1.0 - f.x;
  let idx = floor(hash21(id * 1.71 + vec2f(seed, 0.0)) * u.b.x);
  let grid = u.b.y;
  let auv = (vec2f(idx % grid, floor(idx / grid)) + f) / grid;
  // Explicit level: the loop below skips drops, so implicit derivatives are not allowed here.
  let lod = max(0.0, log2(64.0 / max(cell, 1.0)));
  return textureSampleLevel(atlas, atlasSampler, auv, lod).r;
}

@fragment
fn fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
  let res = u.a.xy;
  let time = u.a.z;
  let yn = 1.0 - frag.y / res.y;
  let layers = u.c.z;
  let stir = u.c.w;
  let wakeCount = f32(arrayLength(&wake));

  var scales = array<f32, 3>(1.0, 1.5, 2.2);
  var weights = array<f32, 3>(1.0, 0.45, 0.22);
  var seeds = array<f32, 3>(0.0, 19.7, 41.3);

  var g = 0.0;
  var headG = 0.0;
  for (var l = 0; l < 3; l++) {
    if (f32(l) >= layers) { break; }
    let cell = u.a.w * scales[l];
    let col = floor(frag.x / cell);
    let variance = mix(0.35, 1.0, hash11(col * 0.37 + seeds[l] + 3.1));
    let sp = u.b.z * mix(1.0, variance, 0.5) * 0.5;
    let off = hash11(col * 1.713 + seeds[l]) * 9.0;
    var wk = vec2f(0.0);
    if (stir > 0.0) {
      let wi = clamp(floor((col + 0.5) * cell / res.x * wakeCount), 0.0, wakeCount - 1.0);
      wk = wake[u32(wi)];
    }
    let t = time * sp + off + sp * wk.x;
    let phase = fract(yn + t);
    let cyc = floor(yn + t);
    let gate = step(hash21(vec2f(col, cyc) + seeds[l]), u.b.w);
    let b = clamp(u.c.x / (phase * 22.0), 0.0, 1.3) - 0.04;
    if (b <= 0.0 || gate < 0.5) { continue; }
    let m = glyphMask(frag.xy, cell, seeds[l] + cyc * 0.173);
    let head = 1.0 - smoothstep(0.0, cell / res.y * 1.2, phase);
    let exc = stir * wk.y;
    g += m * b * weights[l] * (1.0 + head * u.c.y * 1.4) * (1.0 + exc * 1.6);
    headG += m * head * weights[l] * u.c.y * (1.0 + exc * 1.1);
  }
  g = max(g, 0.0);
  let rain = mix(u.color.rgb, u.head.rgb, clamp(headG, 0.0, 1.0));
  let a = clamp(g, 0.0, 1.0) * u.color.w;
  return vec4f(rain * a, a);
}
`;
