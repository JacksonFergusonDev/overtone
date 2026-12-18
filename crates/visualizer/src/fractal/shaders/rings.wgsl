// The rings, in linear HDR light. Kishimisu's folds, with every look's shape
// parameters blended, so a change of look bends one pattern into the next.

fn rot2(v: vec2f, a: f32) -> vec2f {
  let c = cos(a);
  let s = sin(a);
  return vec2f(c * v.x + s * v.y, -s * v.x + c * v.y);
}

fn hash(p: vec2f) -> f32 {
  var p3 = fract(vec3f(p.xyx) * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.x + p3.y) * p3.z);
}

// Distance primitives for the eight folds.
fn sd_hex(p: vec2f) -> f32 {
  let a = abs(p);
  return max(a.x * 0.8660254 + a.y * 0.5, a.y);
}

fn sd_diamond(p: vec2f) -> f32 {
  let a = abs(p);
  return (a.x + a.y) * 0.70710678;
}

fn sd_round_box(p: vec2f, b: vec2f, r: f32) -> f32 {
  let q = abs(p) - b;
  return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_triangle(p0: vec2f) -> f32 {
  let k = 1.7320508;
  let p1 = vec2f(abs(p0.x) - 0.35, p0.y + 0.35 / k);
  let p2 = select(p1, vec2f(p1.x - k * p1.y, -k * p1.x - p1.y) * 0.5, p1.x + k * p1.y > 0.0);
  let p = vec2f(p2.x - clamp(p2.x, -0.7, 0.0), p2.y);
  return -length(p) * sign(p.y);
}

// The angle `a` mirrored into one sector of a kaleidoscope.
fn fold_angle(a: f32, sectors: f32) -> f32 {
  let sector = TAU / sectors;
  return abs(modulo(a + sector * 0.5, sector) - sector * 0.5);
}

// One kick's waveform at `u` around the half circle, from -1 to 1, blended
// between samples as a linear texture would.
fn kick_shape(row: u32, u: f32) -> f32 {
  let at = u * f32(SAMPLES) - 0.5;
  let first = floor(at);
  let i = u32(clamp(first, 0.0, f32(SAMPLES) - 2.0));
  let blend = clamp(at - first, 0.0, 1.0);
  let base = row * SAMPLES + i;
  return mix(kick_shapes[base], kick_shapes[base + 1u], blend) * 2.0 - 1.0;
}

struct Layer {
  q: vec2f,
  light: vec3f,
  lit: f32,
  tint: vec3f,
}

// One ring layer, number `fi` from 0 to 3: folds `q_in` into cells and
// draws the rings of its distance shape. Gives back the folded plane for the
// next layer, the light, how much of it is bright ring, and its tint.
fn layer(q_in: vec2f, fi: f32, r: f32, r0: f32, push: f32) -> Layer {
  let alternate = select(-1.0, 1.0, modulo(fi, 2.0) < 0.5);
  var q = rot2(q_in, (scene.turn.x + scene.turn.y * fi) * mix(1.0, alternate, scene.turn.z));
  q = fract(q * scene.tiling) - 0.5;
  // Only the shapes this look (or the morph) uses are worked out.
  var d = 0.0;
  if (scene.round.x > 0.0) { d += scene.round.x * length(q); }
  if (scene.round.y > 0.0) { d += scene.round.y * sd_hex(q); }
  if (scene.round.z > 0.0) { d += scene.round.z * sd_diamond(q); }
  if (scene.angular.x > 0.0) { d += scene.angular.x * abs(sd_round_box(q, vec2f(0.24), 0.06)); }
  if (scene.angular.y > 0.0) { d += scene.angular.y * abs(sd_triangle(q)); }
  if (scene.angular.z > 0.0) { d += scene.angular.z * min(abs(q.x), abs(q.y)); }
  d *= exp(-r0 * scene.falloff);

  let wave = d * scene.frequency - scene.phase - push * 1.4 + fi * 0.34;
  // Distance to the middle of the nearest ring.
  let s = sin(wave) / scene.frequency;
  let pixel = fwidth(d);
  let period = TAU / scene.frequency;
  // Deeper layers are thinner and dimmer, like rings further from focus;
  // the bass thickens the inner ones while it holds.
  let width = (0.0032 + fi * 0.0014) * (1.0 + scene.swell * 1.3 * exp(-r * 2.2));
  let w = max(width, pixel * 0.8);
  let core = exp(-s * s / (w * w)) * width / w;
  let halo = 0.012 / (1.0 + s * s / (w * w * 16.0));
  // Where rings crowd closer than a few pixels, only their average is
  // left, so they never shimmer or form moire.
  let resolved = smoothstep(2.5, 6.0, period / max(pixel, 1e-6));
  // Kept dim, so crowded rings read as haze rather than a flat fill.
  let average = 0.4 * (width * 1.77 + 0.012 * w * 12.6) / period;
  let ring = mix(average, core + halo, resolved);

  let depth = mix(1.0, 0.3, fi / 3.0);
  let tint = mix(scene.base, scene.accent, clamp(fi / 3.0 * 0.75 + r * 0.2, 0.0, 1.0));
  return Layer(q, tint * ring * depth, core * resolved * depth, tint);
}

@fragment
fn rings(corner: Corner) -> @location(0) vec4f {
  let size = rig.resolution;
  let side = min(size.x, size.y);
  // Y up, as the page's `vUv` had it.
  let screen = vec2f(corner.at.x - 0.5, 0.5 - corner.at.y) * 2.0 * size / side;
  let r = length(screen);
  let around = atan2(screen.y, screen.x + 1e-6);
  let uv = rot2(screen, scene.rotation) / scene.scale;
  let r0 = length(uv);

  // Kicks: each ripple pushes the rings outward where it passes, shaped
  // around the circle by the kick's own waveform.
  var push = 0.0;
  let side01 = abs(modulo(around + PI, TAU) - PI) / PI;
  for (var i = 0u; i < KICKS; i++) {
    let ripple = scene.ripples[i];
    if (ripple.y < 0.004) {
      continue;
    }
    let shape = kick_shape(u32(ripple.w), 0.012 + side01 * 0.976);
    let x = (r - ripple.x - shape * 0.035 * ripple.z) / 0.075;
    push += exp(-x * x) * ripple.y;
  }

  var q = uv;
  if (scene.fold > 0.001) {
    // Folding the angle part of the way keeps every ring's radius, so a
    // morph bends the rings around instead of squashing them.
    var a = atan2(q.y, q.x + 1e-6);
    a = mix(a, fold_angle(a, 6.0), scene.fold);
    q = length(q) * vec2f(cos(a), sin(a));
  }
  if (scene.spiral > 0.001) {
    // Unrolls the plane into Kishimisu's log-polar spiral through the maps
    // (z^k - 1) / k + k, which run from z itself (k = 1) to log z (k = 0)
    // and keep every small shape's proportions on the way.
    let k = 1.0 - scene.spiral;
    let radius = max(length(q), 0.035);
    let a = atan2(q.y, q.x + 1e-6);
    var w = vec2f(log(radius), a);
    if (k > 0.001) {
      w = (pow(radius, k) * vec2f(cos(k * a), sin(k * a)) - vec2f(1.0, 0.0)) / k + vec2f(k, 0.0);
    }
    q = w * mix(vec2f(1.0), vec2f(0.58, 1.5 / PI), scene.spiral) - vec2f(scene.shift * scene.spiral, 0.0);
  }

  // Each layer folds the plane again, a little deeper. They are four calls
  // with their own numbers, not a loop, because the derivative inside
  // `layer` must not sit in a loop on Direct3D's compiler.
  let l0 = layer(q, 0.0, r, r0, push);
  let l1 = layer(l0.q, 1.0, r, r0, push);
  let l2 = layer(l1.q, 2.0, r, r0, push);
  let l3 = layer(l2.q, 3.0, r, r0, push);
  var light = l0.light + l1.light + l2.light + l3.light;
  var lit = l0.lit + l1.lit + l2.lit + l3.lit;
  let tint = l0.tint;
  // Brightest in the middle, falling away toward the edges.
  let centre = 0.05 + 1.9 * exp(-r * r * 1.6);
  light *= centre * 2.2;
  lit *= centre;

  let pale = mix(scene.accent, vec3f(1.0), 0.55);
  // Kicks light the rings they push.
  light += pale * lit * min(push, 1.5) * 6.0;

  // Hats: glints on the outer rings only.
  let outer = smoothstep(0.6, 1.05, r);
  let sector = floor(around / TAU * 72.0);
  for (var i = 0u; i < HATS; i++) {
    let glint = scene.glints[i];
    if (glint.y <= 0.0) {
      continue;
    }
    light += pale * lit * outer * step(0.86, hash(vec2f(sector, glint.x))) * glint.y * 9.0;
  }

  // Claps: a flare runs outward along one sector.
  for (var i = 0u; i < SNARES; i++) {
    let flare = scene.flares[i];
    if (flare.z < 0.003) {
      continue;
    }
    let off = abs(modulo(around - flare.x + PI, TAU) - PI);
    let x = (r - 0.15 - flare.y * 0.95) / 0.2;
    let local = exp(-off * off / 0.06 - x * x);
    light += mix(scene.accent, pale, 0.5) * lit * local * flare.z * 8.0;
  }

  // Downbeats: a ring of light closes in from the edge.
  let closing = 1.5 - scene.ring.x * 1.9;
  var x = (r - closing) / 0.05;
  light += tint * lit * exp(-x * x) * scene.ring.y * step(0.05, closing) * 5.0;

  // The drop's shell flies out from the middle.
  let shell = scene.drop.x * 1.3;
  x = (r - shell) / 0.09;
  light += pale * (lit * 5.0 + 0.05) * exp(-x * x) * scene.drop.y * exp(-max(scene.drop.x - 0.15, 0.0) * 0.9);

  // A build drains the light from the edges inward.
  light *= 1.0 - scene.drain * 0.85 * smoothstep(0.15, 0.9, r);
  light *= scene.glow;
  // A faint pool of the look's color behind the middle; otherwise black.
  light += scene.base * 0.0025 * exp(-r * r * 1.5);
  return vec4f(light, 1.0);
}
