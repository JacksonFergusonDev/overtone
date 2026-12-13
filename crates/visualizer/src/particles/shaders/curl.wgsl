// How fast the fluid turns at each cell, for keeping small whirls alive.

@group(0) @binding(1) var velocity: texture_3d<f32>;
@group(0) @binding(2) var curl: texture_storage_3d<rgba16float, write>;

fn at(cell: vec3i) -> vec3f {
  return textureLoad(velocity, clamp(cell, vec3i(0), vec3i(textureDimensions(velocity)) - 1), 0).xyz;
}

@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let c = vec3i(id);
  let x = at(c + vec3i(1, 0, 0)) - at(c - vec3i(1, 0, 0));
  let y = at(c + vec3i(0, 1, 0)) - at(c - vec3i(0, 1, 0));
  let z = at(c + vec3i(0, 0, 1)) - at(c - vec3i(0, 0, 1));
  let per_unit = f32(textureDimensions(velocity).x) / (4.0 * SPAN);
  let w = vec3f(y.z - z.y, z.x - x.z, x.y - y.x) * per_unit;
  textureStore(curl, c, vec4f(w, length(w)));
}
