// The Fractal's values, which both of its passes read. Needs screen.wgsl and
// rig.wgsl first.
//
// Inspired by the shader art of Kishimisu (https://www.shadertoy.com/user/kishimisu),
// whose folding rings the first look follows. The other seven fold different
// shapes.

const PI = 3.14159265359;
const KICKS = 6u;
const SNARES = 3u;
const HATS = 4u;
const SAMPLES = 128u;

// Matches `Params` in gpu.rs.
struct Params {
  // Weights of the circle, hexagon, and diamond, then the bass swell.
  round: vec3f,
  swell: f32,
  // Weights of the outlined square, outlined triangle, and cross, then how
  // tense the build is.
  angular: vec3f,
  tension: f32,
  // Rotation per layer: fixed, per layer, and how much it alternates; then
  // how far a build has drained the light.
  turn: vec3f,
  drain: f32,
  // The look's color, then the overall light.
  base: vec3f,
  glow: f32,
  accent: vec3f,
  tiling: f32,
  // How far the rings have flowed (wrapped to a turn), the pattern's rotation
  // and size, and its rings per unit of distance.
  phase: f32,
  rotation: f32,
  scale: f32,
  frequency: f32,
  // How quickly rings fade from the center, the six-fold mirror, the spiral.
  falloff: f32,
  fold: f32,
  spiral: f32,
  // How far the spiral look has slid the rings.
  shift: f32,
  // The downbeat ring's age and strength.
  ring: vec2f,
  // The last drop's age, strength, and seed.
  drop: vec3f,
  // Per kick: radius, strength, youth, and waveform row.
  ripples: array<vec4f, 6>,
  // Per snare: direction, age, and strength.
  flares: array<vec4f, 3>,
  // Per hat: sector seed and brightness.
  glints: array<vec4f, 4>,
}

@group(1) @binding(0) var<uniform> scene: Params;
// Each kick's waveform, 128 samples from 0 to 1, one row after another.
@group(1) @binding(1) var<storage, read> kick_shapes: array<f32>;
