// Adds up everything that carries the ink, so that the ink itself only has to
// look it up. Half as fine as the ink, which the flow is smooth enough for.

@group(0) @binding(1) var velocity: texture_2d<f32>;
@group(0) @binding(2) var smooth_clamp: sampler;
@group(0) @binding(3) var current: texture_storage_2d<rgba16float, write>;

// The fluid is coarser than the ink, so smooth it with a cubic, in 4 reads.
fn fluid(p: vec2f) -> vec2f {
  let size = vec2f(textureDimensions(velocity));
  let at = to_uv(p) * size - 0.5;
  let f = fract(at);
  let base = floor(at) + 0.5;
  let w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
  let w3 = f * f * f / 6.0;
  let w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
  let w2 = 1.0 - w0 - w1 - w3;
  let g0 = w0 + w1;
  let g1 = w2 + w3;
  let a = (base - 1.0 + w1 / g0) / size;
  let b = (base + 1.0 + w3 / g1) / size;
  return (textureSampleLevel(velocity, smooth_clamp, vec2f(a.x, a.y), 0.0).xy * g0.x
      + textureSampleLevel(velocity, smooth_clamp, vec2f(b.x, a.y), 0.0).xy * g1.x) * g0.y
    + (textureSampleLevel(velocity, smooth_clamp, vec2f(a.x, b.y), 0.0).xy * g0.x
      + textureSampleLevel(velocity, smooth_clamp, vec2f(b.x, b.y), 0.0).xy * g1.x) * g1.y;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2f(textureDimensions(current));
  let p = (vec2f(id.xy) + 0.5) / size * 2.0 * tank() - tank();
  textureStore(current, id.xy, vec4f(fluid(p) + flow(p), 0.0, 0.0));
}
