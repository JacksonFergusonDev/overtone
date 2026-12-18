// The rig's bloom, as WebGL's HdrStage drew it. Going down, each level
// averages a 13-tap neighborhood of the one above; the first weighs taps by
// their brightness so that one hot particle doesn't flicker. Going up, each
// level adds its share of its own blur to a tent-widened copy of the level
// below, so the glow has a tight core and a long, soft tail. Needs rig.wgsl
// first, for `screen`.

struct Step {
  // One texel of `source` for going down, of `wider` for going up.
  texel: vec2f,
  // Going down: 1 on the first level. Going up: this level's share, and
  // the wider level's (1 once it already holds its own share).
  first: f32,
  share: f32,
  wider_share: f32,
}

@group(1) @binding(0) var source: texture_2d<f32>;
@group(1) @binding(1) var wider: texture_2d<f32>;
@group(1) @binding(2) var<uniform> step: Step;

fn tap(x: f32, y: f32, uv: vec2f) -> vec3f {
  return textureSampleLevel(source, smooth_clamp, uv + vec2f(x, y) * step.texel, 0.0).rgb;
}

fn box(a: vec3f, b: vec3f, c: vec3f, d: vec3f, share: f32) -> vec4f {
  let mean = (a + b + c + d) * 0.25;
  let weight = share * mix(1.0, 1.0 / (1.0 + max(max(mean.r, mean.g), mean.b)), step.first);
  return vec4f(mean * weight, weight);
}

@fragment
fn down(at: Screen) -> @location(0) vec4f {
  let uv = at.uv;
  // `uv` runs downward, so +y here is the row below: the pattern is
  // symmetric, so it doesn't matter.
  let a = tap(-2.0, 2.0, uv);
  let b = tap(0.0, 2.0, uv);
  let c = tap(2.0, 2.0, uv);
  let d = tap(-2.0, 0.0, uv);
  let e = tap(0.0, 0.0, uv);
  let f = tap(2.0, 0.0, uv);
  let g = tap(-2.0, -2.0, uv);
  let h = tap(0.0, -2.0, uv);
  let i = tap(2.0, -2.0, uv);
  let j = tap(-1.0, 1.0, uv);
  let k = tap(1.0, 1.0, uv);
  let l = tap(-1.0, -1.0, uv);
  let m = tap(1.0, -1.0, uv);
  let sum = box(j, k, l, m, 0.5) + box(a, b, d, e, 0.125) + box(b, c, e, f, 0.125)
    + box(d, e, g, h, 0.125) + box(e, f, h, i, 0.125);
  return vec4f(sum.rgb / sum.w, 1.0);
}

fn widen(x: f32, y: f32, uv: vec2f) -> vec3f {
  return textureSampleLevel(wider, smooth_clamp, uv + vec2f(x, y) * step.texel, 0.0).rgb;
}

@fragment
fn up(at: Screen) -> @location(0) vec4f {
  let uv = at.uv;
  let spread = widen(0.0, 0.0, uv) * 4.0
    + (widen(-1.0, 0.0, uv) + widen(1.0, 0.0, uv) + widen(0.0, -1.0, uv) + widen(0.0, 1.0, uv)) * 2.0
    + widen(-1.0, -1.0, uv) + widen(1.0, -1.0, uv) + widen(-1.0, 1.0, uv) + widen(1.0, 1.0, uv);
  let here = textureSampleLevel(source, smooth_clamp, uv, 0.0).rgb;
  return vec4f(here * step.share + spread / 16.0 * step.wider_share, 1.0);
}
