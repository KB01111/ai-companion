/**
 * The animated background, as a single fragment pass over a full-screen triangle.
 *
 * Everything is procedural (no textures, no per-frame allocations): domain-warped fractal noise
 * shapes soft curtains, hashed grids carry up to three depth layers of glowing neon dots that
 * gather into spinning balls and burst apart again, an optional tool effect (sonar, scan, compute,
 * image) is layered on top, and a hash-based dither removes colour banding. Each accent sets how
 * much of the curtains and of the dots it shows.
 * Output is premultiplied so the canvas blends over the page background.
 *
 * Uniform layout (8 × vec4f, then the swarm block):
 *   a = (resolution.x, resolution.y, phase, intensity)
 *   b = (flow, pulse, dot density, tintAmount)
 *   c = (tint.r, tint.g, tint.b, light)
 *   d = (octaves, dot layers, effect id, effect amount)
 *   e = (palette 1 rgb, curtain strength)
 *   f = (palette 2 rgb, dot strength)
 *   g = (palette 3 rgb, dot phase)
 *   h = (pointer.x, pointer.y, pointerStrength, wallTime)   pointer in 0..1 uv, y down
 *   i, j, balls, masks, parts: the swarm, written by engine/swarm.ts (see Params)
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
  // Swarm (engine/swarm.ts): i = (simulated dot count, their bounding circle), j = origins of
  // the flat layers' hide-mask windows, four vec4s per ball, the hide mask, and three vec4s per
  // simulated dot.
  i: vec4f,
  j: vec4f,
  balls: array<vec4f, 12>,
  masks: array<vec4u, 21>,
  parts: array<vec4f, 216>,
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

// ---- Neon dot swarm --------------------------------------------------------------------------
//
// Thousands of small glowing dots drift through the window. Every so often the dots near a point
// gather into a glowing ball that turns like a globe, then it bursts, flinging its dots back out
// with a shock ring. The pointer is a magnet: the dots nearest it are pulled toward it one by one,
// each at its own pace, and dragging across a globe tears dots off it to swarm round the pointer
// until it lets go and they fly home.
//
// A fragment shader cannot loop over thousands of particles, so the dots live on hashed grids in a
// "home" plane, where each pixel only needs its nearest cells. A ball is a radial warp of that
// plane: home points within the capture radius are packed into the ball (more densely toward the
// rim, as points on a sphere look from the front), a ring around it is stretched so the field
// closes in behind, and beyond the outer radius nothing moves. The warp is monotonic in the
// radius, so a pixel finds its home point by bisection, searches the cells around it, and maps
// each dot it finds forward to measure the true on-screen distance. Ball supports never overlap.
//
// Once a ball has gathered it cross-fades into a true sphere of dots (a banded latitude/longitude
// grid) spinning about a tilted axis: each pixel looks up the dots near the sphere points in front
// of and behind it.
//
// The pointer's dots are simulated on the CPU (engine/swarm.ts), which finds them with a copy of
// these formulas (engine/dot-field.ts; keep the two in step). Each simulated dot is hidden here
// through a bit mask and drawn at its simulated position with exactly its own look. The dot
// hashes are integer-only so both sides agree bit for bit.

struct Ball {
  // Centre in screen units: x across 0..aspect, y down 0..1.
  c: vec2f,
  // Formation: 0 scattered, 1 formed, below 0 while bursting outward.
  f: f32,
  // In-plane swirl of the gathering dots at the centre, radians.
  swirl: f32,
  // Formed radius, capture radius (home) and outer radius of the warp.
  rb: f32,
  rcap: f32,
  rout: f32,
  // Palette position for this ball's colour.
  hue: f32,
  // Burst shock ring: radius and brightness.
  shockR: f32,
  shockI: f32,
  // 0..1 globe visibility, its spin and tilt.
  globe: f32,
  spin: f32,
  tilt: f32,
  // Seed of this cycle's globe dots.
  salt: u32,
};

fn ballAt(k: i32) -> Ball {
  let a = u.balls[k * 4];
  let b = u.balls[k * 4 + 1];
  let c = u.balls[k * 4 + 2];
  let d = u.balls[k * 4 + 3];
  return Ball(a.xy, a.z, a.w, b.x, b.y, b.z, b.w, c.x, c.y, c.z, c.w, d.x, u32(d.y + 0.5));
}

// The ball whose warp reaches furthest toward a point.
fn nearestBall(p: vec2f) -> Ball {
  var ball = ballAt(0);
  var q = length(p - ball.c) - ball.rout;
  for (var k = 1; k < 3; k++) {
    let b = ballAt(k);
    let d = length(p - b.c) - b.rout;
    if (d < q) { ball = b; q = d; }
  }
  return ball;
}

// PCG integer hash; engine/dot-field.ts has the same one.
fn pcg(v: u32) -> u32 {
  let state = v * 747796405u + 2891336453u;
  let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
  return (word >> 22u) ^ word;
}

fn ihash(c: vec2i, salt: u32) -> f32 {
  let h = pcg(bitcast<u32>(c.x) ^ pcg(bitcast<u32>(c.y) + salt));
  return f32(h >> 8u) / 16777216.0;
}

// Where a home radius sits once the ball has fully formed.
fn formedRadius(r: f32, b: Ball) -> f32 {
  if (r < b.rcap) {
    let x = r / b.rcap;
    return b.rb * mix(x, x * sqrt(2.0 - x * x), 0.6);
  }
  return b.rb + (r - b.rcap) * (b.rout - b.rb) / (b.rout - b.rcap);
}

fn screenRadius(r: f32, b: Ball) -> f32 {
  if (r >= b.rout) { return r; }
  return mix(r, formedRadius(r, b), b.f);
}

// The inside turns faster than the rim, and the swirl fades out over the stretched ring.
fn swirlAt(r: f32, b: Ball) -> f32 {
  if (r < b.rcap) { return b.swirl * (1.15 - 0.6 * r / b.rcap); }
  return b.swirl * 0.55 * max(1.0 - (r - b.rcap) / (b.rout - b.rcap), 0.0);
}

fn rot(v: vec2f, a: f32) -> vec2f {
  let cs = cos(a);
  let sn = sin(a);
  return vec2f(v.x * cs - v.y * sn, v.x * sn + v.y * cs);
}

// Home point -> screen point.
fn warp(h: vec2f, b: Ball) -> vec2f {
  let v = h - b.c;
  let r = length(v);
  if (r >= b.rout || r < 1e-6 || abs(b.f) < 1e-4) { return h; }
  return b.c + rot(v, swirlAt(r, b)) * (screenRadius(r, b) / r);
}

// Screen point -> home point.
fn unwarp(s: vec2f, b: Ball) -> vec2f {
  let v = s - b.c;
  let rs = length(v);
  if (rs >= b.rout || rs < 1e-6 || abs(b.f) < 1e-4) { return s; }
  var lo = 0.0;
  var hi = b.rout;
  // Ten bisections resolve the home radius to rout/1024, comfortably below one pixel even on a
  // 1600 px-tall window. This runs for every pixel of every frame, so the four extra iterations
  // the first version spent (with a square root each) were pure cost.
  for (var i = 0; i < 10; i++) {
    let mid = 0.5 * (lo + hi);
    if (screenRadius(mid, b) < rs) { lo = mid; } else { hi = mid; }
  }
  let r = 0.5 * (lo + hi);
  return b.c + rot(v / rs, -swirlAt(r, b)) * r;
}

// Push a palette colour toward a saturated neon tube colour, keeping its brightness.
fn neon(c: vec3f) -> vec3f {
  let l = dot(c, vec3f(0.3, 0.55, 0.15));
  return max(mix(vec3f(l), c, 1.6), vec3f(0.0));
}

struct DotFx {
  // Extra brightness where a tool effect passes over the dots.
  flash: f32,
  // 0..1: pull dots onto the centre lines of their columns (compute).
  align: f32,
  // 0..1: dots swell (image).
  swell: f32,
  // 0..1: dots cycle through the palette (image), and the cycle's phase.
  cycle: f32,
  cyclePhase: f32,
};

// Everything about how one dot looks, wherever it is drawn.
struct Look {
  // Where the procedural field puts it.
  pos: vec2f,
  // Grid coordinates for the seam-free search window (cells, or lat/lon for a globe).
  g: vec2f,
  // Depth toward the viewer (globe dots; 1 for flat ones).
  z: f32,
  r: f32,
  bloom: f32,
  // Overall brightness, 0 when the cell holds no dot.
  energy: f32,
  hue: vec3f,
  white: f32,
  coreW: f32,
  glowW: f32,
};

// A white-hot anti-aliased core in a saturated bloom with a long faint tail.
fn drawLook(L: Look, d: f32, px: f32, gain: f32) -> vec4f {
  let r = max(L.r, px * 0.9);
  let core = 1.0 - smoothstep(r - px, r + px, d);
  let gq = d / (r * L.bloom);
  let glow = 1.0 / (1.0 + gq * gq * 2.5) + exp(-gq * 0.45) * 0.08;
  let lum = (core * L.coreW + glow * L.glowW) * L.energy * gain;
  let col = mix(L.hue, vec3f(1.0), core * L.white);
  return vec4f(col * lum, lum);
}

fn layerScale(l: i32) -> f32 { return select(38.0, 16.0, l == 1); }
fn layerDrift(l: i32, bp: f32) -> vec2f { return vec2f(f32(l) * 3.7, bp * (0.35 + 0.25 * f32(l))); }

// A flat-layer dot's place in the home grid, in cells (dotG) and in screen units (home).
fn flatGrid(l: i32, cell: vec2i, bp: f32, align: f32) -> vec2f {
  let salt = u32(l) * 16u;
  let h = ihash(cell, salt);
  let h2 = ihash(cell, salt + 1u);
  let h3 = ihash(cell, salt + 2u);
  let wobble = sin(bp * (1.1 + h2) + h * 6.2831) * 0.08;
  let off = vec2f(mix((h2 - 0.5) * 0.6 + wobble, 0.0, align), (h3 - 0.5) * 0.6);
  return vec2f(cell) + vec2f(0.5) + off;
}

fn flatLook(l: i32, cell: vec2i, bp: f32, time: f32, density: f32, fx: DotFx, ball: Ball,
            c1: vec3f, c2: vec3f, c3: vec3f) -> Look {
  let salt = u32(l) * 16u;
  let h = ihash(cell, salt);
  let h2 = ihash(cell, salt + 1u);
  let h4 = ihash(cell, salt + 3u);
  let scale = layerScale(l);
  let dotG = flatGrid(l, cell, bp, fx.align);
  let home = (dotG - layerDrift(l, bp)) / scale;
  // How much this dot belongs to a formed ball; balls light up dots that were dark.
  let inBall = 1.0 - smoothstep(ball.rcap * 0.8, ball.rcap * 1.05, length(home - ball.c));
  let e = max(ball.f, 0.0) * inBall;
  let share = select(0.56, 0.4, l == 1) * (0.45 + 0.55 * density);
  let shareHere = mix(share, 0.97, e);
  // Once formed, the ball is drawn as the spinning globe instead.
  let present = smoothstep(1.0 - shareHere, 1.0 - shareHere + 0.06, h) * (1.0 - ball.globe * inBall);
  // Half the dots sit on the far side of the ball: smaller and dimmer once it forms.
  let back = step(0.5, fract(h * 7.31));
  let depth = mix(1.0, mix(1.12, 0.72, back), e);
  let burst = clamp(-ball.f / 0.35, 0.0, 1.0);
  let twinkle = 0.7 + 0.3 * sin(time * (0.9 + h2 * 1.3) + h * 40.0);
  let ballCol = neon(ramp3(ball.hue, c1, c2, c3));
  var hue = neon(mix(ramp3(h * 0.97 + f32(l) * 0.31, c1, c2, c3), ballCol, e * 0.65));
  hue = mix(hue, ramp3(h + fx.cyclePhase, c1, c2, c3), fx.cycle * 0.85);
  var L: Look;
  L.pos = warp(home, ball);
  L.g = dotG;
  L.z = 1.0;
  L.r = mix(0.05, 0.09, h4) / scale * (1.0 + fx.swell * 0.6) * depth;
  L.bloom = 3.2 + 0.8 * e;
  L.energy = mix(0.36, 0.85, e) * mix(1.0, 0.5, back * e) * (1.0 + burst * inBall * 1.6)
           * twinkle * present * (1.0 + fx.flash);
  L.hue = hue;
  L.white = mix(0.35, 0.7, e);
  L.coreW = 1.2;
  L.glowW = 0.6;
  return L;
}

// ---- The globe ----

const GLOBE_BANDS: f32 = 16.0;
const GLOBE_EQUATOR: f32 = 34.0;
const PI: f32 = 3.14159265;

// Globe-local -> view space (y up, z toward the viewer): spin about the axis, then tilt it.
fn globeToView(p: vec3f, b: Ball) -> vec3f {
  let cs = cos(b.spin);
  let sn = sin(b.spin);
  let q = vec3f(p.x * cs + p.z * sn, p.y, -p.x * sn + p.z * cs);
  let ct = cos(b.tilt);
  let st = sin(b.tilt);
  return vec3f(q.x, q.y * ct - q.z * st, q.y * st + q.z * ct);
}

fn viewToGlobe(p: vec3f, b: Ball) -> vec3f {
  let ct = cos(b.tilt);
  let st = sin(b.tilt);
  let q = vec3f(p.x, p.y * ct + p.z * st, -p.y * st + p.z * ct);
  let cs = cos(b.spin);
  let sn = sin(b.spin);
  return vec3f(q.x * cs - q.z * sn, q.y, q.x * sn + q.z * cs);
}

fn globeRadius(b: Ball) -> f32 { return max(mix(b.rcap, b.rb, b.f), 1e-3); }

fn bandSize(jj: f32) -> f32 {
  return max(round(GLOBE_EQUATOR * cos(-PI * 0.5 + (jj + 0.5) * PI / GLOBE_BANDS)), 1.0);
}

// One dot of a globe; g holds its latitude and longitude.
fn globeLook(b: Ball, ii: f32, jj: f32, time: f32, fx: DotFx, c1: vec3f, c2: vec3f, c3: vec3f) -> Look {
  let band = PI / GLOBE_BANDS;
  let latc = -PI * 0.5 + (jj + 0.5) * band;
  let cellLon = 2.0 * PI / bandSize(jj);
  let cell = vec2i(i32(ii), i32(jj));
  let salt = 1000u + b.salt * 4u;
  let h = ihash(cell, salt);
  let h2 = ihash(cell, salt + 1u);
  let h3 = ihash(cell, salt + 2u);
  let dLat = latc + (h2 - 0.5) * 0.55 * band;
  let dLon = -PI + (ii + 0.5 + (h3 - 0.5) * 0.55) * cellLon;
  let cl = cos(dLat);
  let q = globeToView(vec3f(sin(dLon) * cl, sin(dLat), cos(dLon) * cl), b);
  let rs = globeRadius(b);
  // Nearer dots are larger and brighter; the far side glows through faintly.
  let depth = 0.5 + 0.5 * q.z;
  let twinkle = 0.75 + 0.25 * sin(time * (1.1 + h3) + h * 40.0);
  let ballCol = neon(ramp3(b.hue, c1, c2, c3));
  var L: Look;
  L.pos = b.c + vec2f(q.x, -q.y) * rs;
  L.g = vec2f(dLat, dLon);
  L.z = q.z;
  L.r = rs * mix(0.018, 0.03, h2) * mix(0.7, 1.15, depth);
  L.bloom = 3.6;
  L.energy = mix(0.28, 1.0, depth * depth) * twinkle * step(0.12, h) * b.globe * (1.0 + fx.flash);
  L.hue = neon(mix(ballCol, ramp3(h * 0.6 + b.hue, c1, c2, c3), 0.3));
  L.white = 0.65 * depth;
  L.coreW = 1.25;
  L.glowW = 0.6;
  return L;
}

// ---- Dots handed to the CPU simulation are hidden from the field ----

fn maskBit(bit: i32) -> bool {
  let word = u.masks[bit / 128][(bit / 32) % 4];
  return ((word >> u32(bit % 32)) & 1u) == 1u;
}

fn flatHidden(l: i32, cell: vec2i) -> bool {
  let size = select(28, 14, l == 1);
  let o = vec2i(select(u.j.xy, u.j.zw, l == 1));
  let c = cell - o;
  if (c.x < 0 || c.y < 0 || c.x >= size || c.y >= size) { return false; }
  return maskBit(select(0, 800, l == 1) + c.y * size + c.x);
}

fn globeHidden(k: i32, ii: f32, jj: f32) -> bool {
  return maskBit(1024 + k * 544 + i32(jj) * 34 + i32(ii));
}

// The flat field, in up to three depth layers:
//   0  fine neon dust, dense; the bulk of every ball
//   1  larger, brighter dots
//   2  big out-of-focus glows that drift by behind the swarm (not pulled into balls)
// Returns the summed colour (weighted by brightness) in rgb and the summed brightness in w.
fn neonDots(s: vec2f, home: vec2f, px: f32, bp: f32, time: f32, layers: i32, density: f32,
            fx: DotFx, ball: Ball, c1: vec3f, c2: vec3f, c3: vec3f) -> vec4f {
  var acc = vec4f(0.0);
  for (var l = 0; l < 2; l++) {
    if (l >= layers) { break; }
    let g0 = home * layerScale(l) + layerDrift(l, bp);
    let base = vec2i(floor(g0)) - vec2i(1);
    for (var j = 0; j < 9; j++) {
      let cell = base + vec2i(j % 3, j / 3);
      let L = flatLook(l, cell, bp, time, density, fx, ball, c1, c2, c3);
      if (L.energy <= 0.0) { continue; }
      // Fade each dot out by its distance in the home grid before it leaves the 3 x 3 search,
      // so the search never shows a seam where the warp packs dots tightly.
      let win = smoothstep(1.0, 0.62, length(L.g - g0));
      if (win <= 0.0 || flatHidden(l, cell)) { continue; }
      acc += drawLook(L, length(s - L.pos), px, win);
    }
  }

  if (layers >= 3) {
    // Far glows: a few large soft discs drifting slowly, behind everything.
    let scale = 4.5;
    let g1 = s * scale + vec2f(7.3, bp * 0.18);
    let base = floor(g1 - vec2f(0.5));
    for (var j = 0; j < 4; j++) {
      let cell = base + vec2f(f32(j % 2), f32(j / 2));
      let h = hash21(cell + vec2f(41.0, 13.0));
      if (h < 0.62) { continue; }
      let h2 = hash21(cell + vec2f(2.9, 7.1));
      let h3 = hash21(cell + vec2f(6.2, 3.3));
      let wob = vec2f(sin(bp * 0.7 + h * 6.28), cos(bp * 0.6 + h2 * 6.28)) * 0.08;
      let rel = g1 - (cell + vec2f(0.5) + (vec2f(h2, h3) - vec2f(0.5)) * 0.4 + wob);
      let d = length(rel);
      let r = mix(0.12, 0.22, h3) * (1.0 + fx.swell * 0.3);
      let lum = exp(-d * d / (r * r) * 1.6) * 0.09 * smoothstep(0.62, 0.7, h)
              * (0.8 + 0.2 * sin(time * 0.5 + h * 20.0)) * (1.0 + fx.flash * 0.5);
      var col = ramp3(h2, c1, c2, c3);
      col = mix(col, ramp3(h + fx.cyclePhase, c1, c2, c3), fx.cycle * 0.85);
      acc += vec4f(col * lum, lum);
    }
  }
  return acc;
}

// The dots near one point of a sphere (view space), keeping only those on the requested side
// (front: z >= 0) so the limb, where the two lookups meet, counts every dot once.
fn globeSide(s: vec2f, pv: vec3f, front: bool, px: f32, time: f32, b: Ball, k: i32, fx: DotFx,
             c1: vec3f, c2: vec3f, c3: vec3f) -> vec4f {
  var acc = vec4f(0.0);
  let pl = viewToGlobe(pv, b);
  let band = PI / GLOBE_BANDS;
  let lat = asin(clamp(pl.y, -1.0, 1.0));
  let lon = atan2(pl.x, pl.z);
  let j0 = floor((lat + PI * 0.5) / band);
  for (var dj = -1; dj <= 1; dj++) {
    let jj = j0 + f32(dj);
    if (jj < 0.0 || jj >= GLOBE_BANDS) { continue; }
    let n = bandSize(jj);
    let cellLon = 2.0 * PI / n;
    let i0 = floor((lon + PI) / cellLon);
    for (var di = -1; di <= 1; di++) {
      let ii = (i0 + f32(di)) - n * floor((i0 + f32(di)) / n);
      let L = globeLook(b, ii, jj, time, fx, c1, c2, c3);
      if (L.energy <= 0.0 || (L.z >= 0.0) != front) { continue; }
      // Seam-free search: fade by the distance in grid cells, as for the flat field.
      var dw = lon - L.g.y;
      dw -= 2.0 * PI * round(dw / (2.0 * PI));
      let win = smoothstep(1.0, 0.62, length(vec2f((lat - L.g.x) / band, dw / cellLon)));
      if (win <= 0.0 || globeHidden(k, ii, jj)) { continue; }
      acc += drawLook(L, length(s - L.pos), px, win);
    }
  }
  return acc;
}

// The formed ball as a sphere of dots turning on its axis.
fn globe(s: vec2f, px: f32, time: f32, b: Ball, k: i32, fx: DotFx,
         c1: vec3f, c2: vec3f, c3: vec3f) -> vec4f {
  // Most of the cycle the ball is not a globe: leave before the division and square root.
  if (b.globe <= 0.001) { return vec4f(0.0); }
  let rs = globeRadius(b);
  var q = (s - b.c) / rs;
  let ql = length(q);
  if (ql > 1.25) { return vec4f(0.0); }
  // Pixels just outside the limb look up the limb itself, for the glow of the dots on it.
  q = q * min(1.0, 0.999 / max(ql, 1e-4));
  let z = sqrt(max(1.0 - dot(q, q), 0.0));
  return globeSide(s, vec3f(q.x, -q.y, z), true, px, time, b, k, fx, c1, c2, c3)
       + globeSide(s, vec3f(q.x, -q.y, -z), false, px, time, b, k, fx, c1, c2, c3);
}

// The ball's own light: a faint inner glow, a bright limb and a halo while formed, and the shock
// ring that races outward when it bursts. Returns brightness; the colour is the ball's.
fn ballLight(s: vec2f, b: Ball) -> f32 {
  let d = length(s - b.c);
  let fade = 1.0 - smoothstep(b.rout * 0.8, b.rout, d);
  if (fade <= 0.0) { return 0.0; }
  let e = pow(max(b.f, 0.0), 1.5);
  let u0 = d / max(screenRadius(b.rcap, b), 1e-3);
  let body = exp(-u0 * u0 * 2.0) * 0.05;
  let limb = exp(-pow((u0 - 1.0) / 0.1, 2.0)) * 0.08;
  let halo = exp(-max(u0 - 1.0, 0.0) * 3.5) * 0.06;
  let sw = (d - b.shockR) / (0.012 + 0.03 * (1.0 - b.shockI));
  let shock = exp(-sw * sw) * b.shockI * 0.5;
  return ((body + limb + halo) * e + shock) * fade;
}

// ---- Simulated dots ----

fn distToSegment(p: vec2f, a: vec2f, b: vec2f) -> f32 {
  let ab = b - a;
  let t = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-10), 0.0, 1.0);
  return length(p - a - ab * t);
}

// The dots the CPU is simulating, each drawn with its own look at its simulated position and
// streaked along its motion; excited (fast or stolen) dots glow hotter.
fn activeDots(s: vec2f, px: f32, bp: f32, time: f32, density: f32, fx: DotFx,
              c1: vec3f, c2: vec3f, c3: vec3f) -> vec4f {
  var acc = vec4f(0.0);
  let count = i32(u.i.x + 0.5);
  if (count == 0 || length(s - u.i.yz) > u.i.w) { return acc; }
  for (var i = 0; i < 72; i++) {
    if (i >= count) { break; }
    let a = u.parts[i * 3];
    let d = distToSegment(s, a.xy, a.zw);
    if (d > 0.06) { continue; }
    let b = u.parts[i * 3 + 1];
    let alpha = u.parts[i * 3 + 2].x;
    let code = i32(b.x + 0.5);
    let stolen = code >= 8;
    let kind = code % 8;
    var L: Look;
    if (kind < 2) {
      let cell = vec2i(i32(round(b.y)), i32(round(b.z)));
      let home = (flatGrid(kind, cell, bp, fx.align) - layerDrift(kind, bp)) / layerScale(kind);
      L = flatLook(kind, cell, bp, time, density, fx, nearestBall(home), c1, c2, c3);
    } else {
      L = globeLook(ballAt(kind - 2), round(b.y), round(b.z), time, fx, c1, c2, c3);
    }
    if (stolen) {
      // Torn loose: bigger, hotter and always fully lit, even from the far side; a tighter halo
      // keeps a crowd of them from merging into one glow.
      L.r *= 1.35;
      L.energy = max(L.energy, 0.8);
      L.white = max(L.white, 0.6);
      L.glowW *= 0.45;
    }
    let gain = alpha * (1.0 + b.w * 0.4) * smoothstep(0.06, 0.035, d);
    acc += drawLook(L, d, px, gain);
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
  let dotsK = u.f.w;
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
  // Only a faint bloom: the dots near the pointer react to it themselves.
  let curtainLum = curtain * breath * curtainK + near * 0.18;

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
  var fx = DotFx(0.0, 0.0, 0.0, 0.0, 0.0);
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
      // Computing: dots line up in columns and bright streaks race up some of the lanes.
      let cx = in.uv.x * 16.0 * aspect;
      let ch = hash21(vec2f(floor(cx), 7.0));
      let lane = smoothstep(0.14, 0.0, abs(fract(cx) - 0.5)) * step(0.55, ch);
      let v = fract(in.uv.y * (2.0 + ch * 2.0) + time * (0.6 + ch * 0.8) + ch * 9.0);
      fx.align = amount * 0.85;
      fx.flash = lane * 0.8 * amount;
      fxLum = lane * pow(1.0 - v, 5.0) * 0.65 * amount;
      fxCol = mix(C1, C2, 0.5);
    } else if (effect == 4) {
      // Images: dots swell and cycle through the palette over a slow colour wash.
      fx.swell = amount;
      fx.cycle = amount;
      fx.cyclePhase = time * 0.12;
      fx.flash = 0.7 * amount;
      let swirl = 0.5 + 0.5 * sin(p.x * 2.0 + p.y * 1.3 + time * 0.7);
      fxLum = 0.24 * amount * swirl * (1.0 - in.uv.y * 0.5);
      fxCol = ramp3(time * 0.08 + p.x * 0.25 + p.y * 0.15, C1, C3, C2);
    }
  }

  // The dot swarm. Find the ball whose warp is nearest; supports never overlap, so it is the
  // only one that can move this pixel or the dots near it.
  let s = vec2f(in.uv.x * aspect, in.uv.y);
  let px = 1.0 / res.y;
  var ball = ballAt(0);
  var ballIndex = 0;
  var nearest = length(s - ball.c) - ball.rout;
  for (var k = 1; k < 3; k++) {
    let b = ballAt(k);
    let q = length(s - b.c) - b.rout;
    if (q < nearest) { ball = b; ballIndex = k; nearest = q; }
  }
  let home = unwarp(s, ball);
  let dots = neonDots(s, home, px, bp, time, layers, density, fx, ball, C1, C2, C3)
           + globe(s, px, time, ball, ballIndex, fx, C1, C2, C3)
           + activeDots(s, px, bp, time, density, fx, C1, C2, C3);
  let ballLum = ballLight(s, ball) * (1.0 + fx.flash * 0.3);
  let ballCol = neon(ramp3(ball.hue, C1, C2, C3));
  // Soft highlight roll-off: where the pointer or a ball packs dots together they stay neon
  // instead of blowing out to white.
  let rawLum = dots.w + ballLum;
  let bubLum = rawLum / (1.0 + rawLum * 0.55) * dotsK;
  var bubCol = select((dots.xyz + ballCol * ballLum) / max(dots.w + ballLum, 1e-4), C2,
                      dots.w + ballLum < 1e-4);
  bubCol = mix(bubCol, tint, tintAmount * 0.4);
  // On a light page pale neon vanishes: give it the accent's colour instead.
  bubCol = mix(bubCol, C1 * 0.85, light * 0.6);

  let total = curtainLum + washLum + bubLum + fxLum;
  let mixed = (col * curtainLum + washCol * washLum + bubCol * bubLum + fxCol * fxLum) / max(total, 1e-4);

  let lum = total * intensity;
  // Soft vignette keeps the corners calm so the title bar and sidebar stay readable.
  let vignette = mix(1.0, 0.72, smoothstep(0.3, 1.35, length(p * vec2f(0.85, 1.1))));
  let maxAlpha = mix(0.62, 0.46, light) * vignette;
  let a0 = clamp(lum * maxAlpha, 0.0, maxAlpha);
  // On a light page the background must be darker and more saturated than the page, or it washes out.
  let rgb0 = mix(mixed, mixed * mixed * 0.9, light * 0.55) * (0.55 + 0.9 * lum) * a0;
  // Premultiplied colour may not exceed alpha. The curtains clamp each channel, which softens them
  // toward white; on the dots that would bleach a saturated neon toward cyan, so where the dots
  // dominate, bright ones become a little more opaque and the colour is scaled down as a whole,
  // keeping its hue.
  let dotShare = bubLum / max(total, 1e-4);
  let peak = max(rgb0.r, max(rgb0.g, rgb0.b));
  let a = mix(a0, max(a0, min(peak, maxAlpha + 0.25)), dotShare);
  var rgb = mix(min(rgb0, vec3f(a0)), rgb0 * min(1.0, a / max(peak, 1e-5)), dotShare);

  // Dither to break up 8-bit banding in the slow gradients.
  let n = (hash21(in.pos.xy + vec2f(phase, 0.0)) - 0.5) / 255.0;
  rgb = clamp(rgb + vec3f(n), vec3f(0.0), vec3f(a));
  return vec4f(rgb, a);
}
`;
