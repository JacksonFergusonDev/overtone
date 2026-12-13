// Shared uniform layout, PRNG, and color helpers for the 3D Flame Fractal.

const PI: f32 = 3.14159265;
const TAU: f32 = 6.28318531;
const WAVE_SPEED: f32 = 3.2;

struct XformGpu {
  m0: vec4f,
  m1: vec4f,
  m2: vec4f,
  v0: vec4f,
  v1: vec4f,
  info: vec4f,
}

struct Params {
  right: vec4f,
  up: vec4f,
  forward: vec4f,
  eye: vec4f,
  time: vec4f,
  size: vec4f,
  motion: vec4f,
  music: vec4f,
  env: vec4f,
  sym_a: vec4f,
  sym_b: vec4f,
  pal_deep: vec4f,
  pal_mid: vec4f,
  pal_bright: vec4f,
  pal_accent: vec4f,
  xforms: array<XformGpu, 6>,
  waves: array<vec4f, 6>,
  wave_origins: array<vec4f, 6>,
  sparks: array<vec4f, 3>,
  glints: array<vec4f, 4>,
}

@group(0) @binding(0) var<uniform> params: Params;

fn scramble(x: u32) -> u32 {
  var v = x * 747796405u + 2891336453u;
  v = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
  return (v >> 22u) ^ v;
}

fn rand01(state: ptr<function, u32>) -> f32 {
  *state = scramble(*state);
  return f32(*state >> 8u) * (1.0 / 16777216.0);
}

fn hash1(n: f32) -> f32 {
  return fract(sin(n) * 43758.5453123);
}

// Cohesive 3-stop palette ramp with subtle warm/cool transition.
fn palette_color(t: f32) -> vec3f {
  let u = clamp(t, 0.0, 1.0);
  if (u < 0.52) {
    return mix(params.pal_deep.rgb, params.pal_mid.rgb, u / 0.52);
  }
  return mix(params.pal_mid.rgb, params.pal_bright.rgb, (u - 0.52) / 0.48);
}

fn rot_y(p: vec3f, a: f32) -> vec3f {
  let s = sin(a);
  let c = cos(a);
  return vec3f(p.x * c + p.z * s, p.y, -p.x * s + p.z * c);
}
