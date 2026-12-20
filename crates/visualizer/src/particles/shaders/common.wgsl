// Shared by every Particles shader. The cloud sits at the origin with a
// radius of about 1, inside a cube of fluid that reaches SPAN each way.

struct Params {
  // Camera axes. The w of each: aspect-corrected lens scales, focus distance.
  right: vec4f,
  up: vec4f,
  forward: vec4f,
  eye: vec4f,          // w: particle count
  axis: vec4f,         // w: spin
  time: vec4f,         // time, dt, frame number, light per particle
  size: vec4f,         // picture width and height, then haze width and height
  looks: vec4f,        // weights of cloud, knot, and galaxy, then radius
  forms: vec4f,        // weights of sphere and hypercube, grip, variation
  pattern: vec4f,      // sphere's waves, turn through 4D, share with structure, fluid's dt
  frame_x: vec4f,      // the shapes' own axes, which turn with the spin; w: the display's headroom
  frame_z: vec4f,      // w: 1 where there is no last picture to blend in
  change: vec4f,       // old look, new look, direction, pace
  sweep: vec4f,        // which way a change sweeps through, how far it is
  mood: vec4f,         // drive, tension, drain, loudness
  bass: vec4f,         // level, pitch, whirlpool phase, mids
  flow: vec4f,         // source, ring push, shiver, dye phase
  drop: vec4f,         // age, strength, downbeat, particle count before this frame
  waves: array<vec4f, 6>,   // radius, push, light, seed
  origins: array<vec4f, 6>, // where each wave started
  leans: array<vec4f, 6>,   // which way it leans
  folds: array<vec4f, 6>,   // which way its lobes point
  jets: array<vec4f, 3>,    // seed, age, push, heat
  streams: array<vec4f, 12>, // directions, four for each jet
  glints: array<vec4f, 4>,  // seed, brightness
}

@group(0) @binding(0) var<uniform> params: Params;

const SPAN: f32 = 2.3;
// Matches WAVE_SPEED in motion.rs.
const WAVE_SPEED: f32 = 3.4;
const TAU: f32 = 6.2831853;

struct Particle {
  place: vec4f,   // position, life left (1 to 0)
  motion: vec2u,  // velocity and heat, packed
  seats: u32,     // its spot in the old look (low half) and the new (high half)
  moved: f32,     // how far it is from the old look to the new, 0 to 1
}
fn unpack_motion(m: vec2u) -> vec4f {
  return vec4f(unpack2x16float(m.x), unpack2x16float(m.y));
}
fn pack_motion(m: vec4f) -> vec2u {
  return vec2u(pack2x16float(m.xy), pack2x16float(m.zw));
}
// 1 when a particle is free of both looks, 0 when it belongs to one.
fn melted(moved: f32) -> f32 {
  let e = smoothstep(0.0, 1.0, moved);
  return 4.0 * e * (1.0 - e);
}

fn to_uvw(p: vec3f) -> vec3f {
  return p / (2.0 * SPAN) + 0.5;
}

// PCG, for numbers that need to be different for every particle and frame.
fn scramble(seed: u32) -> u32 {
  let state = seed * 747796405u + 2891336453u;
  let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
  return (word >> 22u) ^ word;
}
fn random(state: ptr<function, u32>) -> f32 {
  *state = scramble(*state);
  return f32(*state >> 8u) / 16777216.0;
}
fn hash1(n: f32) -> f32 {
  return fract(sin(n * 12.9898 + 4.1414) * 43758.5453);
}
fn on_sphere(a: f32, b: f32) -> vec3f {
  let z = a * 2.0 - 1.0;
  let s = sqrt(max(0.0, 1.0 - z * z));
  return vec3f(s * cos(b * TAU), s * sin(b * TAU), z);
}

// Two directions at right angles to `n`.
fn beside(n: vec3f) -> mat2x3f {
  let a = normalize(cross(n, select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(n.y) > 0.9)));
  return mat2x3f(a, cross(n, a));
}

// Swirls with no sources or sinks, so nothing bunches up in them.
fn swirls(p: vec3f, t: f32) -> vec3f {
  return vec3f(
    sin(p.z + t) + cos(p.y * 1.13 - t * 0.7),
    sin(p.x * 1.07 - t * 0.9) + cos(p.z * 0.94 + t * 0.6),
    sin(p.y * 0.97 + t * 0.8) + cos(p.x * 1.09 - t * 0.5));
}

// How far a kick's wave leans each way, so it isn't a perfect ball.
fn lobes(dir: vec3f, k: u32) -> f32 {
  return 0.72 + 0.34 * dot(dir, params.leans[k].xyz)
    + 0.30 * cos(3.0 * dot(dir, params.folds[k].xyz) + params.waves[k].w);
}

// Streams weave as they go, so they curl up instead of ending in a ball.
fn jet_sway(dir: vec3f, along: f32, seed: f32, age: f32) -> vec3f {
  let sides = beside(dir);
  let turn = along * 8.0 - age * 45.0 + seed;
  return (sides[0] * cos(turn) + sides[1] * sin(turn * 0.83)) * 0.07 * along;
}

// A few specks drift in the space around the cloud, so that kick waves have
// something to cross on their way out.
fn is_loose(i: u32) -> bool {
  return i % 29u == 0u;
}

// What a drop pours out of the center, or a build draws into it. Kept apart
// from the simulated fluid: the pressure solve can't carry a push this strong
// across the grid in one step, and would leave the cloud with square corners.
fn pour(p: vec3f) -> vec3f {
  let r = length(p) / 0.5;
  return p * params.flow.x / 3.0 / (1.0 + r * r * r);
}

const STREAMS: u32 = 4u;
