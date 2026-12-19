// Collects the specks into a picture, blending in the last one to settle them.

@group(0) @binding(1) var<storage, read> specks: array<u32>;
@group(0) @binding(2) var haze: texture_2d<f32>;
@group(0) @binding(3) var before: texture_2d<f32>;
@group(0) @binding(4) var smooth_clamp: sampler;
@group(0) @binding(5) var picture: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(params.size.xy);
  if (any(id.xy >= size)) { return; }
  let cell = 3u * (id.x + id.y * size.x);
  let here = vec3f(f32(specks[cell]), f32(specks[cell + 1u]), f32(specks[cell + 2u])) / 1024.0;
  let uv = (vec2f(id.xy) + 0.5) / params.size.xy;
  let soft = textureSampleLevel(haze, smooth_clamp, uv, 0.0).rgb;
  let fresh = here + soft;
  // The last picture may have been another size.
  let old = textureSampleLevel(before, smooth_clamp, uv, 0.0).rgb;
  // Sixtieths of a second, so faster displays blend the same amount.
  let keep = select(pow(0.58, params.time.y * 60.0), 0.0, params.frame_z.w > 0.5);
  textureStore(picture, id.xy, vec4f(mix(fresh, old, keep), 1.0));
}
