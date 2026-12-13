// Shared by every Ink shader. The picture's short side spans -1 to 1, and y
// points down. The ink lies in a tank a little larger than the picture.

struct Params {
  size: vec4f,     // picture width and height, half extents of the tank
  cells: vec4f,    // fluid cells across and down, ink cells per fluid cell
  time: vec4f,     // time, dt, frame number, share of a score entry since the last
  change: vec4f,   // old look, new look, how far the front is, pace of the flow
  sweep: vec4f,    // which way a change sweeps, how far it reaches, its softness
  mood: vec4f,     // drive, tension, drain, loudness
  bass: vec4f,     // level, pitch, ripple phase, mids
  beat: vec4f,     // kick, number of the kick, downbeat
  drop: vec4f,     // age, strength, burst, seed
  focus: vec4f,    // where builds gather and drops burst, direction of puffs
  marble: vec4f,   // direction the paint flows, speed, spacing of the comb
  comb: vec4f,     // strength of the two combs, their phases
  mandala: vec4f,  // folds, turn, strength of the curls, speed
  foam: vec4f,     // spacing of the cells, version, speed, drift
  wells: array<vec4f, 8>,   // position, rate, voice
  nibs: array<vec4f, 7>,    // position now and a frame ago
  hairs: array<vec4f, 7>,   // half width, voice, angle a frame ago and now
  whirls: array<vec4f, 5>,  // position, spin, radius
  slashes: array<vec4f, 4>, // start, direction
  cuts: array<vec4f, 4>,    // age, push, bend, length
  pops: array<vec4f, 6>,    // position, push, radius
  washes: array<vec4f, 4>,  // the pigment each voice fades to
}

@group(0) @binding(0) var<uniform> params: Params;

const TAU: f32 = 6.2831853;
const DROPS: u32 = 0u;
const MARBLE: u32 = 1u;
const CELLS: u32 = 2u;
const MANDALA: u32 = 3u;
const BRUSH: u32 = 4u;

fn tank() -> vec2f { return params.size.zw; }
fn to_uv(p: vec2f) -> vec2f { return p / (2.0 * tank()) + 0.5; }
fn crossed(v: vec2f) -> vec2f { return vec2f(-v.y, v.x); }
fn turned(v: vec2f, a: f32) -> vec2f {
  let s = sin(a); let c = cos(a);
  return vec2f(c * v.x - s * v.y, s * v.x + c * v.y);
}
fn hash2(p: vec2f) -> vec2f {
  var q = fract(vec3f(p.xyx) * vec3f(0.1031, 0.1030, 0.0973));
  q += dot(q, q.yzx + 33.33);
  return fract((q.xx + q.yz) * q.zy);
}

// When ink was poured, its voice, and how much there is, in 8 bytes.
fn pack_ink(ink: vec3f) -> vec4f {
  return vec4f(ink.x, bitcast<f32>(pack2x16float(ink.yz)), 0.0, 0.0);
}
fn unpack_ink(packed: vec4f) -> vec3f {
  return vec3f(packed.x, unpack2x16float(bitcast<u32>(packed.y)));
}

// How much of the new look there is here: a soft, wavy front crosses the
// picture. The two looks always add up to 1, so the ink is never let go.
fn share(p: vec2f) -> f32 {
  if (params.change.x == params.change.y) { return 1.0; }
  let soft = params.sweep.w;
  let side = dot(p, crossed(params.sweep.xy));
  let along = dot(p, params.sweep.xy) / params.sweep.z
    + 0.10 * sin(side * 3.1 + 1.0) + 0.05 * sin(side * 7.3 - 2.0);
  let front = mix(-1.15 - soft, 1.15 + soft, params.change.z);
  return smoothstep(-soft, soft, front - along);
}
fn weight_of(look: u32, part: f32) -> f32 {
  var w = 0.0;
  if (u32(params.change.x) == look) { w += 1.0 - part; }
  if (u32(params.change.y) == look) { w += part; }
  return w;
}
