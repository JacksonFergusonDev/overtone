// Glow: halve the picture six times, then widen each level into the one above.

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var smooth_clamp: sampler;
@group(0) @binding(2) var target_: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var wider: texture_2d<f32>;

fn tap(at: vec2f, x: f32, y: f32) -> vec3f {
  return textureSampleLevel(source, smooth_clamp, at + vec2f(x, y) / vec2f(textureDimensions(source)), 0.0).rgb;
}
// Bright specks count for less, so that a single one does not flicker.
fn box(a: vec3f, b: vec3f, c: vec3f, d: vec3f, share: f32) -> vec4f {
  let mean = (a + b + c + d) * 0.25;
  let weight = share / (1.0 + max(max(mean.r, mean.g), mean.b));
  return vec4f(mean * weight, weight);
}

@compute @workgroup_size(8, 8)
fn down(@builtin(global_invocation_id) id: vec3u) {
  let size = textureDimensions(target_);
  if (any(id.xy >= size)) { return; }
  let at = (vec2f(id.xy) + 0.5) / vec2f(size);
  let a = tap(at, -2.0, 2.0); let b = tap(at, 0.0, 2.0); let c = tap(at, 2.0, 2.0);
  let d = tap(at, -2.0, 0.0); let e = tap(at, 0.0, 0.0); let f = tap(at, 2.0, 0.0);
  let g = tap(at, -2.0, -2.0); let h = tap(at, 0.0, -2.0); let i = tap(at, 2.0, -2.0);
  let sum = box(tap(at, -1.0, 1.0), tap(at, 1.0, 1.0), tap(at, -1.0, -1.0), tap(at, 1.0, -1.0), 0.5)
    + box(a, b, d, e, 0.125) + box(b, c, e, f, 0.125) + box(d, e, g, h, 0.125) + box(e, f, h, i, 0.125);
  textureStore(target_, id.xy, vec4f(sum.rgb / sum.w, 1.0));
}

fn wide(at: vec2f, x: f32, y: f32) -> vec3f {
  return textureSampleLevel(wider, smooth_clamp, at + vec2f(x, y) / vec2f(textureDimensions(wider)), 0.0).rgb;
}

@compute @workgroup_size(8, 8)
fn up(@builtin(global_invocation_id) id: vec3u) {
  let size = textureDimensions(target_);
  if (any(id.xy >= size)) { return; }
  let at = (vec2f(id.xy) + 0.5) / vec2f(size);
  let sum = wide(at, 0.0, 0.0) * 4.0
    + (wide(at, -1.0, 0.0) + wide(at, 1.0, 0.0) + wide(at, 0.0, -1.0) + wide(at, 0.0, 1.0)) * 2.0
    + wide(at, -1.0, -1.0) + wide(at, 1.0, -1.0) + wide(at, -1.0, 1.0) + wide(at, 1.0, 1.0);
  textureStore(target_, id.xy, vec4f(tap(at, 0.0, 0.0) * 0.45 + sum / 16.0 * 0.62, 1.0));
}
