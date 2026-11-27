/**
 * The animated background, as a single fragment pass over a full-screen triangle.
 *
 * Everything is procedural (no textures, no per-frame allocations): domain-warped fractal noise
 * shapes soft curtains (each accent sets how strongly), accents that turn the curtains down get a
 * soft wash and slow rays from above instead, an optional tool effect (sonar, scan, compute,
 * image) is layered on top, and a hash-based dither removes colour banding. The falling layer is
 * the glyph rain (glyph.wgsl.ts), drawn on its own canvas above this one.
 * Output is premultiplied so the canvas blends over the page background.
 *
 * Uniform layout (8 × vec4f; 128 bytes):
 *   a = (resolution.x, resolution.y, phase, intensity)
 *   b = (flow, pulse, unused, tintAmount)
 *   c = (tint.r, tint.g, tint.b, light)
 *   d = (octaves, unused, effect id, effect amount)
 *   e = (palette 1 rgb, curtain strength)
 *   f = (palette 2 rgb, unused)
 *   g = (palette 3 rgb, unused)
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

// Loops smoothly through the three palette colours as t advances.
fn ramp3(t: f32, c1: vec3f, c2: vec3f, c3: vec3f) -> vec3f {
  let k = fract(t) * 3.0;
  let f = smoothstep(0.0, 1.0, fract(k));
  if (k < 1.0) { return mix(c1, c2, f); }
  if (k < 2.0) { return mix(c2, c3, f); }
  return mix(c3, c1, f);
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4f {
  let res = u.a.xy;
  let phase = u.a.z;
  let intensity = u.a.w;
  let flow = u.b.x;
  let pulse = u.b.y;
  let tintAmount = u.b.w;
  let tint = u.c.xyz;
  let light = u.c.w;
  let oct = i32(u.d.x);
  let effect = i32(u.d.z + 0.5);
  let amount = u.d.w;
  let C1 = u.e.xyz;
  let curtainK = u.e.w;
  let C2 = u.f.xyz;
  let C3 = u.g.xyz;
  let pointerStrength = u.h.z;
  let time = u.h.w;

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
  let height = 1.0 - smoothstep(-0.1, 0.95, in.uv.y + sway);
  // A slower, wider curtain behind the first one gives the sky depth (parallax).
  let ridge2 = 0.5 + 0.5 * sin(w.x * 1.1 - phase * 0.11 + fbm(w * 0.9 + vec2f(3.3, phase * 0.07), oct) * 3.0);
  let height2 = 1.0 - smoothstep(0.05, 1.05, in.uv.y + sway * 0.6);
  // A folded ribbon drifts across the upper margins. Reuse the flow field for its
  // broad skirt and narrow crest so both travel together at every quality level.
  let foldY = 0.18 + 0.14 * sin(w.x * 2.8 + phase * 0.17) + sway * 0.32;
  let distance = in.uv.y - foldY;
  let skirt = 1.0 - smoothstep(0.0, 0.23, abs(distance + 0.048));
  let crest = 1.0 - smoothstep(0.0, 0.048, abs(distance));
  let margin = smoothstep(0.08, 0.48, abs(in.uv.x - 0.5));
  let ribbon = (skirt * 0.42 + crest * 0.32) * mix(0.2, 1.0, margin);
  let curtain = pow(ridge, 2.2) * height * 0.6 + pow(ridge2, 2.6) * height2 * 0.28 + ribbon;

  // Colour: palette 1 into 2 across x, palette 3 at the high-noise crests; then lean toward the state tint.
  let m1 = smoothstep(-0.6, 0.6, w.x + (q.x - 0.5));
  let m2 = smoothstep(0.1, 0.9, q.y);
  var col = mix(mix(C1, C2, m1), C3, m2 * 0.6);
  col = mix(col, C3, near * 0.35);
  col = mix(col, tint, tintAmount);

  let breath = 1.0 + pulse * 0.22 * sin(phase * 1.6);
  // Only a faint bloom: the rain near the pointer is stirred by the pointer itself.
  let curtainLum = curtain * breath * curtainK + near * 0.18;

  // Accents that turn the curtains down get a soft glow from above instead, so the window
  // never goes flat.
  // Soft light rays fan down from just above the top edge and drift slowly.
  let washD = length((in.uv - vec2f(0.5, -0.12)) * vec2f(aspect * 0.55, 1.15));
  let rayDir = in.uv - vec2f(0.32, -0.25);
  let rayAngle = atan2(rayDir.x * aspect, rayDir.y);
  let rays = pow(vnoise(vec2f(rayAngle * 7.0, time * 0.03)), 2.0) * (1.0 - smoothstep(0.1, 1.3, length(rayDir)));
  let washLum = (1.0 - curtainK) * (0.3 * (1.0 - smoothstep(0.0, 1.15, washD)) + 0.16 * rays + ribbon * 0.8) * breath;
  let washCol = mix(mix(C1, C3, smoothstep(0.1, 0.9, in.uv.x)), C2, rays * 0.35);

  // Tool effects. Only the active one runs, and none runs while the amount is zero.
  var fxLum = 0.0;
  var fxCol = C2;
  if (amount > 0.001) {
    if (effect == 1) {
      // Web: sonar rings spread from just above the message box while a beam sweeps round.
      let origin = vec2f(0.0, 0.2) * vec2f(aspect, 1.0);
      let v = p - origin;
      let dist = length(v);
      var rings = 0.0;
      for (var k = 0; k < 3; k++) {
        let rk = fract(time * 0.24 + f32(k) / 3.0) * 1.7;
        rings += exp(-abs(dist - rk) * 22.0) * (1.0 - rk / 1.7);
      }
      let beam = pow(max(cos(atan2(v.y, v.x) - time * 0.8), 0.0), 18.0) * exp(-dist * 1.4);
      fxLum = (rings * 0.3 + beam * 0.38) * amount;
      fxCol = mix(C2, C1, 0.35);
    } else if (effect == 2) {
      // Reading: a band of light travels down the window, leaving a faint trail above it.
      let y = fract(time * 0.18) * 1.4 - 0.2;
      let dy = in.uv.y - y;
      let band = exp(-dy * dy / 0.0025);
      let trail = select(0.0, exp(dy * 7.0), dy < 0.0) * 0.25;
      fxLum = (band * 0.36 + trail * 0.35) * amount;
      fxCol = mix(C2, vec3f(1.0), 0.3);
    } else if (effect == 3) {
      // Computing: bright streaks race up some of the lanes (the rain packs denser too).
      let cx = in.uv.x * 16.0 * aspect;
      let ch = hash21(vec2f(floor(cx), 7.0));
      let lane = smoothstep(0.14, 0.0, abs(fract(cx) - 0.5)) * step(0.55, ch);
      let v = fract(in.uv.y * (2.0 + ch * 2.0) + time * (0.45 + ch * 0.6) + ch * 9.0);
      fxLum = lane * pow(1.0 - v, 5.0) * 0.65 * amount;
      fxCol = mix(C1, C2, 0.5);
    } else if (effect == 4) {
      // Images: a slow wash that cycles through the palette.
      let swirl = 0.5 + 0.5 * sin(p.x * 2.0 + p.y * 1.3 + time * 0.5);
      fxLum = 0.24 * amount * swirl * (1.0 - in.uv.y * 0.5);
      fxCol = ramp3(time * 0.06 + p.x * 0.25 + p.y * 0.15, C1, C3, C2);
    }
  }

  let total = curtainLum + washLum + fxLum;
  let mixed = (col * curtainLum + washCol * washLum + fxCol * fxLum) / max(total, 1e-4);

  let lum = total * intensity;
  // Soft vignette keeps the corners calm so the title bar and sidebar stay readable.
  let vignette = mix(1.0, 0.72, smoothstep(0.3, 1.35, length(p * vec2f(0.85, 1.1))));
  let maxAlpha = mix(0.62, 0.46, light) * vignette;
  let a0 = clamp(lum * maxAlpha, 0.0, maxAlpha);
  // On a light page the background must be darker and more saturated than the page, or it washes out.
  let rgb0 = mix(mixed, mixed * mixed * 0.9, light * 0.55) * (0.55 + 0.9 * lum) * a0;
  // Premultiplied colour may not exceed alpha; clamping each channel softens bright curtains
  // toward white, which suits them.
  let a = a0;
  var rgb = min(rgb0, vec3f(a0));

  // Dither to break up 8-bit banding in the slow gradients.
  let n = (hash21(in.pos.xy + vec2f(phase, 0.0)) - 0.5) / 255.0;
  rgb = clamp(rgb + vec3f(n), vec3f(0.0), vec3f(a));
  return vec4f(rgb, a);
}
`;
