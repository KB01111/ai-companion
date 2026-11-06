/**
 * The aurora background, as a single fragment pass over a full-screen triangle.
 *
 * Everything is procedural (no textures, no per-frame allocations): domain-warped fractal noise
 * shapes the curtains, a hashed grid provides drifting particles for tool activity, and a
 * hash-based dither removes colour banding. Output is premultiplied so the canvas blends over
 * the page background.
 *
 * Uniform layout (8 × vec4f, 128 bytes):
 *   a = (resolution.x, resolution.y, phase, intensity)
 *   b = (flow, pulse, particles, tintAmount)
 *   c = (tint.r, tint.g, tint.b, light)
 *   d = (octaves, reserved, reserved, reserved)
 *   e = (palette 1 rgb, reserved)   teal
 *   f = (palette 2 rgb, reserved)   indigo
 *   g = (palette 3 rgb, reserved)   orchid
 *   h = (pointer.x, pointer.y, pointerStrength, wallTime)   pointer in 0..1 uv, y down
 */
export const AURORA_WGSL = /* wgsl */ `
struct Params {
  a: vec4f,
  b: vec4f,
  c: vec4f,
  d: vec4f,
  e: vec4f,
  f: vec4f,
  g: vec4f,
  h: vec4f,
};

@group(0) @binding(0) var<uniform> u: Params;

struct VsOut {
  @builtin(position) pos: vec4f,
  @location(0) uv: vec2f,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VsOut {
  // One oversized triangle covers the viewport; cheaper than a quad and no seam.
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var o: VsOut;
  o.pos = vec4f(corners[i], 0.0, 1.0);
  // uv.y = 0 at the top of the screen.
  o.uv = vec2f(corners[i].x * 0.5 + 0.5, 0.5 - corners[i].y * 0.5);
  return o;
}

fn hash21(p: vec2f) -> f32 {
  var q = fract(p * vec2f(123.34, 456.21));
  q += dot(q, q + 45.32);
  return fract(q.x * q.y);
}

fn vnoise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let s = f * f * (3.0 - 2.0 * f);
  let a = hash21(i);
  let b = hash21(i + vec2f(1.0, 0.0));
  let c = hash21(i + vec2f(0.0, 1.0));
  let d = hash21(i + vec2f(1.0, 1.0));
  return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

// Octave count is a uniform so auto-tuning can trade detail for frame time without recompiling.
// The normaliser keeps overall brightness roughly constant across octave counts.
fn fbm(p0: vec2f, octaves: i32) -> f32 {
  var p = p0;
  var amp = 0.5;
  var sum = 0.0;
  var norm = 0.0;
  for (var i = 0; i < octaves; i++) {
    norm += amp;
    sum += amp * vnoise(p);
    p = p * 2.03 + vec2f(17.1, 9.2);
    amp *= 0.5;
  }
  return sum / norm * 0.9375; // 0.9375 = the 4-octave total, so full quality is unchanged
}

fn particles(uv: vec2f, aspect: f32, t: f32) -> f32 {
  var acc = 0.0;
  for (var l = 0; l < 2; l++) {
    let layer = f32(l);
    let scale = 13.0 + layer * 11.0;
    var g = vec2f(uv.x * aspect, uv.y) * scale;
    g.y += t * (0.35 + 0.22 * layer); // drift upward
    let id = floor(g);
    let f = fract(g) - vec2f(0.5);
    let h = hash21(id + vec2f(layer * 7.0, 3.0));
    let off = vec2f(hash21(id + vec2f(3.1, 1.7)), hash21(id + vec2f(9.7, 5.3))) - vec2f(0.5);
    let d = length(f - off * 0.6);
    let twinkle = 0.5 + 0.5 * sin(t * 2.0 + h * 6.2831);
    acc += smoothstep(0.1, 0.0, d) * step(0.58, h) * twinkle;
  }
  return acc;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4f {
  let res = u.a.xy;
  let phase = u.a.z;
  let intensity = u.a.w;
  let flow = u.b.x;
  let pulse = u.b.y;
  let particleAmount = u.b.z;
  let tintAmount = u.b.w;
  let tint = u.c.xyz;
  let light = u.c.w;
  let oct = i32(u.d.x);
  let C1 = u.e.xyz;
  let C2 = u.f.xyz;
  let C3 = u.g.xyz;
  let pointerStrength = u.h.z;

  let aspect = res.x / res.y;
  let p = (in.uv - vec2f(0.5)) * vec2f(aspect, 1.0);

  // The pointer gently pulls the curtains toward it and lights a soft bloom around it.
  let pp = (u.h.xy - vec2f(0.5)) * vec2f(aspect, 1.0);
  let toPointer = p - pp;
  let pd2 = dot(toPointer, toPointer);
  let near = exp(-pd2 * 7.0) * pointerStrength;

  // Domain-warped flow field.
  let q = vec2f(
    fbm(p * 1.4 + vec2f(0.0, phase * 0.10), oct),
    fbm(p * 1.4 + vec2f(5.2, 1.3 - phase * 0.08), oct)
  );
  let w = p + (q - vec2f(0.5)) * 0.85 * flow - toPointer * near * 0.22;

  // Curtains: bright ridges that fade toward the bottom, where the composer sits.
  let ridge = 0.5 + 0.5 * sin(w.x * 2.2 + fbm(w * 1.8 + vec2f(phase * 0.15, 0.0), oct) * 4.0 + phase * 0.2);
  let sway = (fbm(vec2f(w.x * 1.5, phase * 0.05), oct) - 0.5) * 0.5;
  let height = smoothstep(0.95, -0.1, in.uv.y + sway);
  // A slower, wider curtain behind the first one gives the sky depth (parallax).
  let ridge2 = 0.5 + 0.5 * sin(w.x * 1.1 - phase * 0.11 + fbm(w * 0.9 + vec2f(3.3, phase * 0.07), oct) * 3.0);
  let height2 = 1.0 - smoothstep(0.05, 1.05, in.uv.y + sway * 0.6);
  let curtain = pow(ridge, 2.2) * height + pow(ridge2, 2.6) * height2 * 0.4;

  // Colour: teal into indigo across x, orchid at the high-noise crests; then lean toward the state tint.
  let m1 = smoothstep(-0.6, 0.6, w.x + (q.x - 0.5));
  let m2 = smoothstep(0.1, 0.9, q.y);
  var col = mix(mix(C1, C2, m1), C3, m2 * 0.6);
  col = mix(col, C3, near * 0.35);
  col = mix(col, tint, tintAmount);

  let breath = 1.0 + pulse * 0.22 * sin(phase * 1.6);
  let glow = curtain * breath + near * 0.55;
  let spark = particles(in.uv, aspect, phase) * particleAmount * height;

  let lum = (glow + spark * 0.8) * intensity;
  // Soft vignette keeps the corners calm so the title bar and sidebar stay readable.
  let vignette = mix(1.0, 0.72, smoothstep(0.3, 1.35, length(p * vec2f(0.85, 1.1))));
  let maxAlpha = mix(0.62, 0.46, light) * vignette;
  let a = clamp(lum * maxAlpha, 0.0, maxAlpha);
  // On a light page the aurora must be darker and more saturated than the page, or it washes out.
  var rgb = mix(col, col * col * 0.9, light * 0.55) * (0.55 + 0.9 * lum);

  // Dither to break up 8-bit banding in the slow gradients.
  let n = (hash21(in.pos.xy + vec2f(phase, 0.0)) - 0.5) / 255.0;
  rgb = clamp(rgb * a + vec3f(n), vec3f(0.0), vec3f(a));
  return vec4f(rgb, a);
}
`;
