/**
 * The interface-effects overlay: glowing rims, halos and orbs drawn around or into specific
 * elements of the page, on a transparent canvas layered above the content.
 *
 * Every region is a rounded rectangle given in canvas pixels. The shader only paints a thin band
 * around the edge (rim), a soft glow outside it (halo) or a small filled disc (orb), so the UI
 * underneath stays readable and clickable. Output is premultiplied alpha.
 *
 * Uniform layout (6 × vec4f header, then 8 regions × 2 × vec4f; 352 bytes):
 *   a = (canvas.x, canvas.y, time, intensity)
 *   b = (regionCount, light, unit, tintAmount)      unit = canvas pixels per CSS pixel
 *   c = (tint.r, tint.g, tint.b, pulse)
 *   d, e, f = palette 1, 2, 3 (rgb, reserved)
 *   regions[2i]     = (x, y, width, height)
 *   regions[2i + 1] = (kind, cornerRadius, level, seed)   kind 0 rim, 1 halo, 2 orb
 */
export const FX_WGSL = /* wgsl */ `
struct Params {
  a: vec4f,
  b: vec4f,
  c: vec4f,
  d: vec4f,
  e: vec4f,
  f: vec4f,
  regions: array<vec4f, 16>,
};

@group(0) @binding(0) var<uniform> u: Params;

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

// Signed distance to a rounded box centred on the origin (negative inside).
fn rbox(p: vec2f, h: vec2f, r: f32) -> f32 {
  let q = abs(p) - h + vec2f(r);
  return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// Loops smoothly through the three palette colours as t advances.
fn ramp(t: f32, c1: vec3f, c2: vec3f, c3: vec3f) -> vec3f {
  let k = fract(t) * 3.0;
  let f = smoothstep(0.0, 1.0, fract(k));
  if (k < 1.0) { return mix(c1, c2, f); }
  if (k < 2.0) { return mix(c2, c3, f); }
  return mix(c3, c1, f);
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4f {
  let t = u.a.z;
  let intensity = u.a.w;
  let count = i32(u.b.x);
  let light = u.b.y;
  let unit = max(u.b.z, 0.5);
  let tintAmount = u.b.w;
  let tint = u.c.xyz;
  let pulse = u.c.w;
  let c1 = u.d.xyz;
  let c2 = u.e.xyz;
  let c3 = u.f.xyz;
  let px = in.pos.xy;

  var acc = vec4f(0.0);
  for (var i = 0; i < 8; i++) {
    if (i >= count) { break; }
    let rect = u.regions[i * 2];
    let prm = u.regions[i * 2 + 1];
    let level = prm.z;
    if (level < 0.01) { continue; }

    let hs = rect.zw * 0.5;
    let rel = px - (rect.xy + hs);
    let kind = i32(prm.x + 0.5);
    // The overlay covers the whole window, but every effect is a thin band or a small disc.
    // Reject the empty pixels before any SDF, trig or exponential. The padding covers the whole
    // falloff, so the cut leaves no visible rectangular edge: the rim's 14-unit bloom has decayed
    // to 0.06% at 96, the halo's 12-unit glow to 0.07% at 72, and the orb is invisible past 2.5x
    // its half-size.
    var pad = max(24.0 * unit, min(hs.x, hs.y) * 2.5);
    if (kind == 0) { pad = 96.0 * unit; }
    else if (kind == 1) { pad = 72.0 * unit; }
    if (abs(rel.x) > hs.x + pad || abs(rel.y) > hs.y + pad) { continue; }
    let seed = prm.w;
    var col = vec3f(0.0);
    var alpha = 0.0;

    if (kind == 0) {
      // Rim: a gradient edge that turns slowly, with a brighter comet that circles it.
      let rad = min(prm.y, min(hs.x, hs.y));
      let d = rbox(rel, hs, rad);
      let ang = atan2(rel.y, rel.x);
      let turn = ang / 6.2831853 + 0.5;
      col = mix(ramp(turn + t * 0.06 + seed, c1, c2, c3), tint, tintAmount * 0.55);
      let comet = pow(max(cos(ang - t * (0.7 + pulse * 0.6) - seed * 6.0), 0.0), 6.0);
      let line = 1.0 - smoothstep(0.0, 1.6 * unit, abs(d + 0.8 * unit));
      let outside = smoothstep(-0.5 * unit, 0.5 * unit, d);
      let bloom = exp(-max(d, 0.0) / (14.0 * unit)) * outside;
      let inner = exp(-max(-d, 0.0) / (9.0 * unit)) * (1.0 - outside);
      alpha = line * (0.45 + 0.55 * comet) + bloom * (0.26 + 0.5 * comet) + inner * (0.1 + 0.2 * comet);
    } else if (kind == 1) {
      // Halo: a soft pulsing glow around a small element.
      let rad = min(prm.y, min(hs.x, hs.y));
      let d = rbox(rel, hs, rad);
      let breathe = 1.0 + 0.22 * sin(t * 1.8 + seed * 6.0) * (0.4 + pulse);
      let outside = smoothstep(-0.5 * unit, 0.5 * unit, d);
      let g = exp(-max(d, 0.0) / (10.0 * unit * breathe));
      col = mix(ramp(t * 0.05 + seed + rel.x / max(hs.x, 1.0) * 0.12, c1, c2, c3), tint, tintAmount * 0.7);
      alpha = g * (0.5 * outside + 0.12 * (1.0 - outside));
    } else {
      // Orb: a small plasma ball for "working" indicators.
      let r = length(rel) / max(min(hs.x, hs.y), 1.0);
      let inside = 1.0 - smoothstep(0.9, 1.0, r);
      let q = rel / max(hs.x, 1.0);
      let n = vnoise(q * 2.2 + vec2f(t * 0.6, seed * 10.0));
      let n2 = vnoise(q * 4.3 - vec2f(t * 0.8, 0.0));
      let swirl = n * 0.6 + n2 * 0.4;
      let base = mix(ramp(swirl + t * 0.12 + seed, c1, c2, c3), tint, tintAmount * 0.5);
      let core = pow(1.0 - clamp(r, 0.0, 1.0), 1.4);
      col = mix(base, vec3f(1.0), core * 0.35);
      let glow = exp(-max(r - 1.0, 0.0) * 3.2) * (1.0 - inside) * 0.5;
      alpha = inside * (0.78 + 0.22 * sin(t * 3.0 + seed * 6.0)) + glow;
    }

    // On a light page, bright pastels vanish: deepen the colour instead of lightening it.
    col = mix(col, col * col * 0.85, light * 0.5);
    let a = clamp(alpha * level * intensity, 0.0, 1.0);
    acc = vec4f(col * a, a) + acc * (1.0 - a);
  }
  return acc;
}
`;
