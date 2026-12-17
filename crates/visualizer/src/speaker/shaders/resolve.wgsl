// Puts the picture together: the speaker, sharp where it is in focus and
// blurred where it isn't, and the air's specks, blended with the last
// frame's air to settle them. Only the air is blended: the speaker is drawn
// sharp at every moment.

@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var blurred: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> specks: array<u32>;
@group(0) @binding(4) var before: texture_2d<f32>;
@group(0) @binding(5) var smooth_clamp: sampler;
@group(0) @binding(6) var air_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var picture: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(params.size.xy);
  if (any(id.xy >= size)) { return; }
  let uv = (vec2f(id.xy) + 0.5) / params.size.xy;
  let sharp = textureLoad(scene, id.xy, 0);
  let soft = textureSampleLevel(blurred, smooth_clamp, uv, 0.0).rgb;
  let radius = abs(sharp.a) * params.size.y;
  let speaker = mix(sharp.rgb, soft, smoothstep(0.6, 2.2, radius));
  let cell = 3u * (id.x + id.y * size.x);
  let fresh = vec3f(f32(specks[cell]), f32(specks[cell + 1u]), f32(specks[cell + 2u])) / 1024.0;
  // The last frame's air may have been another size.
  let old = textureSampleLevel(before, smooth_clamp, uv, 0.0).rgb;
  let air = mix(fresh, old, params.blend.x);
  textureStore(air_out, id.xy, vec4f(air, 1.0));
  textureStore(picture, id.xy, vec4f(speaker + air, 1.0));
}
