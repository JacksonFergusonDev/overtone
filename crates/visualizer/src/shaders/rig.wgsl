// Needs screen.wgsl first. What every visualizer drawn through the rig shares: particle seeds, a
// tiling noise volume, samplers, the size of the picture, and the clock.
// A scene's own values come in group 1; the picture and its bloom in group
// 2, for the grade; and what one pass reads from another in group 3.

const TAU = 6.2831853;

struct Rig {
  resolution: vec2f,
  time: f32,
  // Seconds since the last frame.
  dt: f32,
  // How far past SDR white the display can go right now.
  headroom: f32,
}

@group(0) @binding(0) var<storage, read> seeds: array<vec4f>;
@group(0) @binding(1) var noise_volume: texture_3d<f32>;
@group(0) @binding(2) var smooth_repeat: sampler;
@group(0) @binding(3) var smooth_clamp: sampler;
@group(0) @binding(4) var<uniform> rig: Rig;

// Four octaves of smooth noise from 0 to 1 that tile every unit.
fn noise3(p: vec3f) -> f32 {
  return textureSampleLevel(noise_volume, smooth_repeat, p, 0.0).r;
}

fn hash1(n: f32) -> f32 {
  return fract(sin(n) * 43758.5453);
}

fn on_sphere(a: f32, b: f32) -> vec3f {
  let z = a * 2.0 - 1.0;
  return vec3f(sqrt(max(0.0, 1.0 - z * z)) * vec2f(cos(b * TAU), sin(b * TAU)), z);
}

// A bell curve from two uniform numbers.
fn bell(a: f32, b: f32) -> f32 {
  return sqrt(-2.0 * log(max(a, 1e-4))) * cos(b * TAU);
}

// smoothstep that also runs downhill, from 1 at `a` to 0 at `b` when
// `a > b`. WGSL leaves that undefined, so backends may disagree.
fn ease(a: f32, b: f32, x: f32) -> f32 {
  let t = clamp((x - a) / (b - a), 0.0, 1.0);
  return t * t * (3.0 - 2.0 * t);
}

// GLSL's mod, which keeps the sign of `y` rather than of `x`.
fn modulo(x: f32, y: f32) -> f32 {
  return x - y * floor(x / y);
}

// Full-screen passes use `corners` from screen.wgsl, which comes first:
// `Corner.at` runs from 0 to 1 with y pointing down, like wgpu textures.
// WebGL's `vUv` is `vec2f(at.x, 1.0 - at.y)`.

// Where a particle lands and how it looks. `at` is in clip space, y up;
// `size` is its width in pixels, and 0 hides it. Scenes write
// `fn place(seed: vec4f, index: u32) -> Point`, which runs once per
// particle in a compute pass (dots_place.wgsl).
struct Point {
  at: vec2f,
  size: f32,
  light: vec3f,
  bokeh: f32,
}

// A particle that isn't drawn. A function rather than a struct `const`,
// which Metal would have to build with a global constructor it refuses.
fn hidden() -> Point {
  return Point(vec2f(2.0), 0.0, vec3f(0.0), 0.0);
}
