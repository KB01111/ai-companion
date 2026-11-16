/**
 * The animated background, as a single fragment pass over a full-screen triangle.
 *
 * Everything is procedural (no textures, no per-frame allocations): domain-warped fractal noise
 * shapes soft curtains, hashed grids carry up to three depth layers of drifting bokeh bubbles, an
 * optional tool effect (sonar, scan, compute, image) is layered on top, and a hash-based dither
 * removes colour banding. Each accent sets how much of the curtains and of the bubbles it shows.
 * Output is premultiplied so the canvas blends over the page background.
 *
 * Uniform layout (8 × vec4f, 128 bytes):
 *   a = (resolution.x, resolution.y, phase, intensity)
 *   b = (flow, pulse, bubble density, tintAmount)
 *   c = (tint.r, tint.g, tint.b, light)
 *   d = (octaves, bubble layers, effect id, effect amount)
 *   e = (palette 1 rgb, curtain strength)
 *   f = (palette 2 rgb, bubble strength)
 *   g = (palette 3 rgb, bubble phase)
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

// The studio the bubbles reflect, looked up by a reflected ray direction (y up, z toward the
// viewer): a dim sky lit from above in the accent's ice colour, a blue bounce from below, a round
// softbox key light up and to the left, and a long strip light low on the right.
fn studio(dir: vec3f, c1: vec3f, c2: vec3f, c3: vec3f) -> vec3f {
  var env = mix(c3 * 0.25, c2 * 1.1, smoothstep(-0.35, 0.95, dir.y));
  env += c1 * 0.6 * smoothstep(0.1, -0.9, dir.y);
  // A bright horizon: grazing reflections at the silhouette pick it up as a glowing rim.
  env += mix(c2, vec3f(1.0), 0.3) * 0.7 * pow(1.0 - abs(dir.y), 3.0);
  let key = normalize(vec3f(-0.72, 0.6, 0.35));
  let k = dot(dir, key);
  env += vec3f(1.0) * (smoothstep(0.88, 0.935, k) * 7.0 + pow(max(k, 0.0), 16.0) * 0.9);
  let strip = normalize(vec3f(0.75, -0.35, 0.56));
  env += mix(c1, vec3f(1.0), 0.45) * smoothstep(0.8, 0.9, dot(dir, strip)) * 2.6;
  return env;
}

// A ray-traced soap bubble. Each pixel's view ray hits a sphere; the hit gives a surface normal,
// from which come the Fresnel reflectance, the reflected studio and the colour of thin-film
// interference in a soap film whose thickness drains toward the bottom and swirls over time.
// Both the near (outer) and far (inner) side of the film reflect, which gives a bubble its
// paired highlights. The film is so thin that light passing through is not bent, so the body
// stays clear: only reflected light is added. rel and r are in cell units, y down.
// Returns colour weighted by brightness in rgb and brightness in w.
fn soapBubble(rel: vec2f, r: f32, px: f32, h: f32, time: f32,
              c1: vec3f, c2: vec3f, c3: vec3f) -> vec4f {
  let d = length(rel);
  let aa = max(px, r * 0.02);
  // A faint glow just outside the silhouette, as a lens would bloom a bright rim.
  let outside = exp(-max(d - r, 0.0) / (r * 0.18)) * smoothstep(r - aa, r + aa, d) * 0.14;
  let cover = 1.0 - smoothstep(r - aa, r + aa, d);
  if (cover <= 0.0) {
    return vec4f(mix(c2, vec3f(1.0), 0.4) * outside, outside);
  }
  let q = rel / r;
  let z = sqrt(max(1.0 - dot(q, q), 0.0));
  let n = vec3f(q.x, -q.y, z); // y up
  let cosI = max(z, 0.02);     // the view ray is (0, 0, -1), so N·V = z

  // Fresnel (Schlick) for water, then thin-film interference in the soap film.
  let f = 0.02 + 0.98 * pow(1.0 - cosI, 5.0);
  let sinT = sqrt(max(1.0 - cosI * cosI, 0.0)) / 1.33;
  let cosT = sqrt(max(1.0 - sinT * sinT, 0.0));
  let swirl = vnoise(n.xy * 2.6 + vec2f(h * 13.0, time * 0.12))
            + 0.5 * vnoise(n.xy * 5.3 - vec2f(time * 0.09, h * 7.0));
  let drain = clamp(0.5 - n.y * 0.45, 0.0, 1.0); // thicker toward the bottom
  let thickness = mix(140.0, 780.0, clamp(swirl * 0.45 + drain * 0.55, 0.0, 1.0));
  let phase = 4.0 * 3.14159265 * 1.33 * thickness * cosT / vec3f(650.0, 532.0, 450.0);
  let rawFilm = 0.5 - 0.5 * cos(phase);
  // Keep the physics but calm the rainbow a little toward the accent's ice colour.
  let film = mix(rawFilm, vec3f(dot(rawFilm, vec3f(0.33))) * mix(vec3f(1.0), c2, 0.5), 0.25);
  let reflectance = min(4.0 * f * film, vec3f(1.0));

  // Front of the film: reflect the studio about the outward normal.
  let dirFront = reflect(vec3f(0.0, 0.0, -1.0), n);
  let front = studio(dirFront, c1, c2, c3) * reflectance;
  // Back of the film, seen through the front: the inward-facing side mirrors the studio the
  // other way round and is dimmed by passing the front surface twice.
  let nb = vec3f(n.x, n.y, -n.z);
  let back = studio(reflect(vec3f(0.0, 0.0, -1.0), -nb), c1, c2, c3) * reflectance * 0.55 * (1.0 - f);
  // The hottest centre of the key light's reflection blows out to white, as on a camera sensor.
  let key = normalize(vec3f(-0.72, 0.6, 0.35));
  let hot = pow(max(dot(dirFront, key), 0.0), 220.0) * 1.4;

  // Exposure: a soap film reflects only a few percent, so the studio is metered up.
  let light = ((front + back) * 2.2 + vec3f(hot)) * cover;
  let lum = max(dot(light, vec3f(0.3, 0.5, 0.2)), 0.0);
  return vec4f(light + mix(c2, vec3f(1.0), 0.4) * outside, lum + outside);
}

struct BubbleFx {
  // Extra brightness where a tool effect passes over a bubble.
  flash: f32,
  // 0..1: pull bubbles onto the centre lines of their columns (compute).
  align: f32,
  // 0..1: bubbles swell (image).
  swell: f32,
  // 0..1: bubbles cycle through the palette (image), and the cycle's phase.
  cycle: f32,
  cyclePhase: f32,
};

// Drifting bubbles in three depth layers, each drawn the way a camera would see it:
//   far   tiny glowing points with a soft halo; the brightest flash a four-point glint
//   mid   in-focus glass bubbles: a thin anti-aliased rim with faint thin-film colour, a fresnel
//         edge, a main and a second highlight, a nearly clear body and a soft outer glow
//   near  large out-of-focus bokeh discs, flat with a slightly brighter edge
// Every grid cell may hold one bubble. Each pixel checks the four nearest cells, so bubbles and
// their glow can cross cell borders without being clipped. Returns the summed colour (weighted
// by brightness) in rgb and the summed brightness in w.
fn bokeh(uv: vec2f, aspect: f32, pxUv: f32, bp: f32, time: f32, layers: i32, density: f32,
         fx: BubbleFx, c1: vec3f, c2: vec3f, c3: vec3f) -> vec4f {
  var acc = vec4f(0.0);
  for (var l = 0; l < 3; l++) {
    if (l >= layers) { break; }
    let layer = f32(l);
    let scale = select(select(2.7, 5.2, l == 1), 10.0, l == 0);
    var g = vec2f(uv.x * aspect, uv.y) * scale;
    // Rising: the grid slides up, nearer layers faster (parallax).
    g.y += bp * (0.45 + 0.3 * layer);
    g.x += layer * 3.7;
    // One screen pixel in cell units, for anti-aliasing thin edges at any render scale.
    let px = pxUv * scale;
    // How many cells hold a bubble: some always, more while the assistant works.
    let share = select(select(0.3, 0.42, l == 1), 0.6, l == 0) * (0.4 + 0.6 * density);
    let base = floor(g - vec2f(0.5));
    for (var j = 0; j < 4; j++) {
      let cell = base + vec2f(f32(j % 2), f32(j / 2));
      let seed = cell + vec2f(layer * 17.0, layer * 5.0);
      let h = hash21(seed);
      let present = smoothstep(1.0 - share, 1.0 - share + 0.06, h);
      if (present <= 0.0) { continue; }
      let h2 = hash21(seed + vec2f(3.1, 1.7));
      let h3 = hash21(seed + vec2f(9.7, 5.3));
      let h4 = hash21(seed + vec2f(1.3, 8.9));

      let wobble = sin(bp * (1.1 + h2) + h * 6.2831) * 0.06;
      var off = vec2f((h2 - 0.5) * 0.5 + wobble, (h3 - 0.5) * 0.5);
      off.x = mix(off.x, 0.0, fx.align);
      let rel = g - (cell + vec2f(0.5) + off);
      let d = length(rel);
      if (d > 0.72) { continue; }
      let twinkle = 0.85 + 0.15 * sin(time * (0.8 + h2) + h * 40.0);

      var lum = 0.0;
      var col = c2;
      if (l == 0) {
        let r = mix(0.045, 0.1, h4) * (1.0 + fx.swell * 0.5);
        let core = exp(-d * d / (r * r) * 2.5);
        let halo = exp(-d / (r * 2.4)) * 0.22;
        // The brightest few flash a soft four-point glint now and then.
        let flare = smoothstep(0.82, 1.0, h4) * max(sin(time * (0.5 + h2) + h * 30.0), 0.0);
        let star = (exp(-abs(rel.x) / (px * 1.4)) * exp(-abs(rel.y) / (r * 3.5))
                  + exp(-abs(rel.y) / (px * 1.4)) * exp(-abs(rel.x) / (r * 3.5))) * flare * 0.5;
        lum = (core * 0.85 + halo + star) * 0.6;
        col = mix(mix(c2, c1, 0.35), vec3f(1.0), core * 0.55 + star * 0.3);
      } else if (l == 1) {
        let r = min(mix(0.16, 0.33, h4) * (1.0 + fx.swell * 0.3), 0.42);
        let b = soapBubble(rel, r, px, h, time, c1, c2, c3);
        lum = b.w;
        col = b.xyz / max(b.w, 1e-4);
      } else {
        let r = min(mix(0.28, 0.42, h4) * (1.0 + fx.swell * 0.2), 0.44);
        let soft = r * 0.14 + px;
        let disc = smoothstep(r, r - soft, d);
        let edge = disc * smoothstep(r * 0.55, r * 0.93, d);
        lum = disc * 0.12 + edge * 0.11;
        col = mix(c1, c2, 0.45);
      }
      lum *= present * twinkle * (1.0 + fx.flash);
      if (lum <= 0.0) { continue; }
      col = mix(col, ramp3(h + fx.cyclePhase, c1, c2, c3), fx.cycle * 0.85);
      acc += vec4f(col * lum, lum);
    }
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
  let density = u.b.z;
  let tintAmount = u.b.w;
  let tint = u.c.xyz;
  let light = u.c.w;
  let oct = i32(u.d.x);
  let layers = i32(u.d.y + 0.5);
  let effect = i32(u.d.z + 0.5);
  let amount = u.d.w;
  let C1 = u.e.xyz;
  let curtainK = u.e.w;
  let C2 = u.f.xyz;
  let bubbleK = u.f.w;
  let C3 = u.g.xyz;
  let bp = u.g.w;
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
  let height = smoothstep(0.95, -0.1, in.uv.y + sway);
  // A slower, wider curtain behind the first one gives the sky depth (parallax).
  let ridge2 = 0.5 + 0.5 * sin(w.x * 1.1 - phase * 0.11 + fbm(w * 0.9 + vec2f(3.3, phase * 0.07), oct) * 3.0);
  let height2 = 1.0 - smoothstep(0.05, 1.05, in.uv.y + sway * 0.6);
  let curtain = pow(ridge, 2.2) * height + pow(ridge2, 2.6) * height2 * 0.4;

  // Colour: palette 1 into 2 across x, palette 3 at the high-noise crests; then lean toward the state tint.
  let m1 = smoothstep(-0.6, 0.6, w.x + (q.x - 0.5));
  let m2 = smoothstep(0.1, 0.9, q.y);
  var col = mix(mix(C1, C2, m1), C3, m2 * 0.6);
  col = mix(col, C3, near * 0.35);
  col = mix(col, tint, tintAmount);

  let breath = 1.0 + pulse * 0.22 * sin(phase * 1.6);
  let curtainLum = curtain * breath * curtainK + near * 0.45;

  // Accents that turn the curtains down get a soft glow from above instead, so the window
  // never goes flat.
  // Soft light rays fan down from just above the top edge and drift slowly.
  let washD = length((in.uv - vec2f(0.5, -0.12)) * vec2f(aspect * 0.55, 1.15));
  let rayDir = in.uv - vec2f(0.32, -0.25);
  let rayAngle = atan2(rayDir.x * aspect, rayDir.y);
  let rays = pow(vnoise(vec2f(rayAngle * 7.0, time * 0.04)), 2.0) * smoothstep(1.3, 0.1, length(rayDir));
  let washLum = (1.0 - curtainK) * (0.3 * smoothstep(1.15, 0.0, washD) + 0.16 * rays) * breath;
  let washCol = mix(mix(C1, C3, smoothstep(0.1, 0.9, in.uv.x)), C2, rays * 0.35);

  // Tool effects. Only the active one runs, and none runs while the amount is zero.
  var fx = BubbleFx(0.0, 0.0, 0.0, 0.0, 0.0);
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
        let rk = fract(time * 0.32 + f32(k) / 3.0) * 1.7;
        rings += exp(-abs(dist - rk) * 22.0) * (1.0 - rk / 1.7);
      }
      let beam = pow(max(cos(atan2(v.y, v.x) - time * 1.1), 0.0), 18.0) * exp(-dist * 1.4);
      fx.flash = rings * 2.2 * amount;
      fxLum = (rings * 0.3 + beam * 0.38) * amount;
      fxCol = mix(C2, C1, 0.35);
    } else if (effect == 2) {
      // Reading: a band of light travels down the window, leaving a faint trail above it.
      let y = fract(time * 0.25) * 1.4 - 0.2;
      let dy = in.uv.y - y;
      let band = exp(-dy * dy / 0.0025);
      let trail = select(0.0, exp(dy * 7.0), dy < 0.0) * 0.25;
      fx.flash = band * 3.0 * amount;
      fxLum = (band * 0.36 + trail * 0.35) * amount;
      fxCol = mix(C2, vec3f(1.0), 0.3);
    } else if (effect == 3) {
      // Computing: bubbles line up in columns and bright streaks race up some of the lanes.
      let cx = in.uv.x * 16.0 * aspect;
      let ch = hash21(vec2f(floor(cx), 7.0));
      let lane = smoothstep(0.14, 0.0, abs(fract(cx) - 0.5)) * step(0.55, ch);
      let v = fract(in.uv.y * (2.0 + ch * 2.0) + time * (0.6 + ch * 0.8) + ch * 9.0);
      fx.align = amount * 0.85;
      fx.flash = lane * 0.8 * amount;
      fxLum = lane * pow(1.0 - v, 5.0) * 0.65 * amount;
      fxCol = mix(C1, C2, 0.5);
    } else if (effect == 4) {
      // Images: bubbles swell and cycle through the palette over a slow colour wash.
      fx.swell = amount;
      fx.cycle = amount;
      fx.cyclePhase = time * 0.12;
      fx.flash = 0.7 * amount;
      let swirl = 0.5 + 0.5 * sin(p.x * 2.0 + p.y * 1.3 + time * 0.7);
      fxLum = 0.24 * amount * swirl * (1.0 - in.uv.y * 0.5);
      fxCol = ramp3(time * 0.08 + p.x * 0.25 + p.y * 0.15, C1, C3, C2);
    }
  }

  let bub = bokeh(in.uv, aspect, 1.0 / res.y, bp, time, layers, density, fx, C1, C2, C3);
  let bubLum = bub.w * bubbleK;
  var bubCol = select(bub.xyz / max(bub.w, 1e-4), C2, bub.w < 1e-4);
  bubCol = mix(bubCol, tint, tintAmount * 0.5);
  // On a light page white bubbles vanish: give them the accent's colour instead.
  bubCol = mix(bubCol, C1 * 0.85, light * 0.6);

  let total = curtainLum + washLum + bubLum + fxLum;
  let mixed = (col * curtainLum + washCol * washLum + bubCol * bubLum + fxCol * fxLum) / max(total, 1e-4);

  let lum = total * intensity;
  // Soft vignette keeps the corners calm so the title bar and sidebar stay readable.
  let vignette = mix(1.0, 0.72, smoothstep(0.3, 1.35, length(p * vec2f(0.85, 1.1))));
  let maxAlpha = mix(0.62, 0.46, light) * vignette;
  let a = clamp(lum * maxAlpha, 0.0, maxAlpha);
  // On a light page the background must be darker and more saturated than the page, or it washes out.
  var rgb = mix(mixed, mixed * mixed * 0.9, light * 0.55) * (0.55 + 0.9 * lum);

  // Dither to break up 8-bit banding in the slow gradients.
  let n = (hash21(in.pos.xy + vec2f(phase, 0.0)) - 0.5) / 255.0;
  rgb = clamp(rgb * a + vec3f(n), vec3f(0.0), vec3f(a));
  return vec4f(rgb, a);
}
`;
