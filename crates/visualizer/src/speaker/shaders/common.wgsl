// Shared by every Speaker shader. A three-way tower speaker stands on a dark
// floor, and the air in the room around it carries the sound it plays.
//
// World units are meters. The speaker stands at the origin with its front at
// z = FRONT, facing +z. Positions on the front (`b`) are x across and height
// above the cabinet's base.

struct Params {
  size: vec4f,       // picture width and height, blur width and height
  time: vec4f,       // time, dt, frame number, light per particle
  eye: vec4f,        // camera position, particle count
  right: vec4f,      // camera axes; w: 1 / tan(half the field of view),
  up: vec4f,         //   focus distance,
  forward: vec4f,    //   and aperture
  key: vec4f,        // the key light's position
  key_color: vec4f,
  rim: vec4f,        // the rim light's position
  rim_color: vec4f,
  sound: vec4f,      // speed, samples a second, seconds since the newest, floor's echo
  blend: vec4f,      // share of the last frame's air to keep
  travel: array<vec4f, 3>,  // per driver: innermost and outermost travel, meters
  dwell: array<vec4f, 3>,   // per driver: share of the frame at each tap
  sources: array<vec4f, 4>, // per source of sound: center, push
  shapes: array<vec4f, 4>,  // per source: light, beam, back, absorption
}

@group(0) @binding(0) var<uniform> params: Params;

const TAU: f32 = 6.2831853;
const PI: f32 = 3.14159265;
const FRONT: f32 = 0.21;
const BASE: f32 = 0.025;
const SUB: vec2f = vec2f(0.0, 0.33);
const SUB_R: f32 = 0.162;
const WOOF: vec2f = vec2f(0.0, 0.665);
const WOOF_R: f32 = 0.105;
const TWEET: vec2f = vec2f(0.0, 0.885);
const TWEET_R: f32 = 0.07;
const PORT: vec2f = vec2f(0.0, 0.085);
// Largest out-of-focus blur of the speaker, as a share of the picture's height.
const MAX_BLUR: f32 = 0.01;
// Matches motion.rs.
const DRIVERS: u32 = 3u;
const TAPS: u32 = 3u;
const HISTORY: u32 = 512u;
const SOURCES: u32 = 4u;

// Signed blur for something t meters from the camera, as a share of the
// picture's height: negative in front of the focus, positive behind it.
fn blur_at(t: f32, most: f32) -> f32 {
  return clamp(params.forward.w * (t - params.up.w) / max(t, 1e-3), -most, most);
}

// The direction through a point of the picture, -1 to 1 across its height.
fn ray(at: vec2f) -> vec3f {
  return normalize(params.forward.xyz * params.right.w + params.right.xyz * at.x + params.up.xyz * at.y);
}

fn hash(n: u32) -> u32 {
  var x = n;
  x ^= x >> 16u;
  x *= 0x7feb352du;
  x ^= x >> 15u;
  x *= 0x846ca68bu;
  x ^= x >> 16u;
  return x;
}

fn unit(n: u32) -> f32 {
  return f32(hash(n) >> 8u) / 16777216.0;
}
