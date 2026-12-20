// Shared by every Black Hole shader. A port of the page's former `blackHoleShader.ts`.
//
// The hole sits at the origin of view space (x right, y up, z toward the
// viewer) and its horizon has radius 2. Both the gas, worked out per pixel,
// and the particles look up their bent light paths in the tables from
// `paths.rs`, so nothing marches a ray.

struct Params {
  size: vec4f,         // picture width and height, gas width and height
  time: vec4f,         // time, dt, frame number, defocus
  looks: vec4f,        // weights of the three looks, mids
  primary: vec4f,      // the section's primary color, vocal
  secondary: vec4f,    // the section's secondary color, light per particle
  axis: vec4f,         // the disk's axis, flow
  mood: vec4f,         // infall, zoom, drive, tension
  glow: vec4f,         // drain, swell, jet, jet age
  drop: vec4f,         // age, strength, seed, the display's headroom
  waves: array<vec4f, 6>,   // radius, brightness, height, youth
  flares: array<vec4f, 3>,  // seed, age, brightness
  glints: array<vec4f, 4>,  // seed, brightness
  layers: array<vec4f, 5>,  // where each layer of particles starts, and how many it has
}

@group(0) @binding(0) var<uniform> params: Params;
// Per kick, 128 samples of its waveform; then 128 cells of bass, each level
// and ripple; then the 128 bands of the spectrum.
@group(0) @binding(1) var<storage, read> signals: array<f32>;
@group(0) @binding(2) var noise: texture_3d<f32>;
@group(0) @binding(3) var rays: texture_2d<f32>;
@group(0) @binding(4) var images: texture_2d<f32>;
@group(0) @binding(5) var smooth_clamp: sampler;
@group(0) @binding(6) var smooth_wrap: sampler;

const TAU: f32 = 6.2831853;
const CAMERA: f32 = 34.0;
const CRITICAL: f32 = 5.196152;
const MAX_B: f32 = 35.046398;
// Short sides of the window per unit of tangent.
const LENS: f32 = 0.84;
const INNER: f32 = 5.4;
const OUTER: f32 = 23.0;
// Match motion.rs and paths.rs.
const KICKS: u32 = 6u;
const SAMPLES: u32 = 128u;
const RING_CELLS: u32 = 128u;
const RING_START: f32 = 5.0;
const RING_SPAN: f32 = 20.0;
const GAS_CYCLE: f32 = 4.0;
const RAY_ANGLE: f32 = 9.424778;
const RAY_ROWS: f32 = 512.0;
const RAY_STEPS: f32 = 512.0;
const CAPTURED_SHARE: f32 = 0.35;
const IMAGE_ANGLES: f32 = 256.0;
const IMAGE_DEPTHS: f32 = 256.0;

fn by_look(a: vec3f, b: vec3f, c: vec3f) -> vec3f {
  return a * params.looks.x + b * params.looks.y + c * params.looks.z;
}
// Each look runs from a deep tone through a hot one to near white.
fn deep_tone() -> vec3f {
  return mix(by_look(vec3f(0.95, 0.16, 0.03), vec3f(0.06, 0.20, 1.0), vec3f(0.20, 0.10, 1.0)), params.primary.rgb, 0.06);
}
fn hot_tone() -> vec3f {
  return by_look(vec3f(1.0, 0.50, 0.17), vec3f(0.28, 0.58, 1.0), vec3f(0.66, 0.36, 1.0));
}
fn pale_tone() -> vec3f {
  return by_look(vec3f(1.0, 0.86, 0.68), vec3f(0.80, 0.91, 1.0), vec3f(1.0, 0.88, 0.90));
}
// The color of gas from cold (0) to white-hot (1).
fn glow(heat: f32) -> vec3f {
  let tint = mix(deep_tone(), hot_tone(), smoothstep(0.10, 0.55, heat));
  return mix(tint, pale_tone(), smoothstep(0.50, 1.15, heat));
}

// A table of `count` values, blended between neighbors like a texture.
fn table(start: u32, stride: u32, count: u32, at: f32) -> f32 {
  let x = clamp(at, 0.0, f32(count - 1u));
  let i = min(u32(x), count - 2u);
  let t = x - f32(i);
  return mix(signals[start + i * stride], signals[start + (i + 1u) * stride], t);
}
// Band 0 to 1, as the page's 128-texel spectrum texture gives it.
fn spectrum(band: f32) -> f32 {
  return table(SAMPLES * KICKS + RING_CELLS * 2u, 1u, SAMPLES, band * f32(SAMPLES) - 0.5);
}
fn kick_shape(kick: u32, along: f32) -> f32 {
  return table(SAMPLES * kick, 1u, SAMPLES, along * f32(SAMPLES) - 0.5);
}
fn noise3(p: vec3f) -> f32 {
  return textureSampleLevel(noise, smooth_wrap, p, 0.0).r;
}
fn modulo(a: f32, b: f32) -> f32 {
  return a - b * floor(a / b);
}
fn square(x: f32) -> f32 {
  return x * x;
}
// Orbits are quicker close in, as Kepler has it.
fn orbit_rate(r: f32) -> f32 {
  return pow(INNER / r, 1.5);
}
// Two directions spanning the disk.
fn disk_a() -> vec3f {
  return normalize(cross(params.axis.xyz, vec3f(0.0, 0.0, 1.0)));
}
fn disk_c() -> vec3f {
  return cross(params.axis.xyz, disk_a());
}
// The drop lights the disk again from the inside out.
fn drop_front() -> f32 {
  return 4.0 + 46.0 * (1.0 - exp(-params.drop.x * 1.5));
}
fn drop_fade() -> f32 {
  return params.drop.y * exp(-params.drop.x * 1.7);
}

// Bass passing a point on its way out: its level, then its ripple.
fn bass_at(r: f32) -> vec2f {
  let cell = clamp((r - RING_START) / RING_SPAN, 0.0, 1.0) * f32(RING_CELLS - 1u);
  let start = SAMPLES * KICKS;
  return vec2f(table(start, 2u, RING_CELLS, cell), table(start + 1u, 2u, RING_CELLS, cell));
}

struct Shock {
  // The brightness of each kick's shock here, how young it is, and how thin
  // it leaves the gas behind.
  crest: vec3f,
  // Height of the disk's middle.
  height: f32,
}

fn shock(r: f32, around: f32) -> Shock {
  var out = Shock(vec3f(0.0), 0.0);
  let fold = abs(modulo(around + 0.5 * TAU, TAU) - 0.5 * TAU) / (0.5 * TAU);
  for (var i = 0u; i < KICKS; i++) {
    let wave = params.waves[i];
    var d = r - wave.x;
    if (wave.y < 0.004 || d > 4.5 || d < -8.0) { continue; }
    // Two samples either side round off the corners between stored points.
    let spot = 0.012 + fold * 0.976;
    let shape = kick_shape(i, spot - 0.008) + kick_shape(i, spot + 0.008) - 1.0;
    // Steep in front, with a wake behind. Any steeper and the front would
    // jump clear of itself between frames instead of gliding.
    d += shape * 0.30 * wave.z;
    let front = exp(-d * d * select(1.4, 3.5, d > 0.0));
    let swell = exp(-d * d * select(0.30, 1.6, d > 0.0));
    out.height += (0.35 + shape * 0.95) * swell * wave.y * wave.z * smoothstep(5.0, 9.0, r);
    let wake = exp(-square((d + 3.2) * 0.50)) + 0.6 * exp(-square((d - 1.9) * 0.9));
    out.crest += vec3f(front, front * wave.w, wake) * smoothstep(0.0, 0.35, wave.y) * vec3f(wave.y, wave.y, 1.0);
  }
  return out;
}

// A particle as it lands on the picture.
struct Dot {
  // Where, from -1 to 1 across the picture.
  middle: vec2f,
  // How many pixels wide; 0 when it can't be seen.
  size: f32,
  bokeh: f32,
  light: vec3f,
  unused: f32,
}
const HIDDEN = Dot(vec2f(0.0), 0.0, 0.0, vec3f(0.0), 0.0);

// u along the ray of table row `row` (0 to 1), `angle` around the hole.
fn ray_at(row: f32, angle: f32) -> f32 {
  let at = vec2f(
    (angle / RAY_ANGLE * (RAY_STEPS - 1.0) + 0.5) / RAY_STEPS,
    (row * (RAY_ROWS - 1.0) + 0.5) / RAY_ROWS);
  return textureSampleLevel(rays, smooth_clamp, at, 0.0).r;
}
// The table row of the ray that passes the hole at `b`.
fn row_of(b: f32) -> f32 {
  if (b < CRITICAL) {
    return CAPTURED_SHARE * (1.0 - pow(1.0 - b / CRITICAL, 1.0 / 3.0));
  }
  return CAPTURED_SHARE + (1.0 - CAPTURED_SHARE) * pow((b - CRITICAL) / (MAX_B - CRITICAL), 1.0 / 3.0);
}
// Where a point on the picture is, in units of the short side from the middle,
// with y up.
fn view_at(uv: vec2f) -> vec2f {
  let side = min(params.size.x, params.size.y);
  return (uv - 0.5) * params.size.xy / side / (params.mood.y * LENS);
}
