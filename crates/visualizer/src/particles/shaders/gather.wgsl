// How much fluid piles up in each cell, for the pressure solve to spread.

@group(0) @binding(1) var stirred: texture_3d<f32>;
@group(0) @binding(2) var<storage, read_write> excess: array<f32>;

fn at(cell: vec3i) -> vec3f {
  return textureLoad(stirred, clamp(cell, vec3i(0), vec3i(textureDimensions(stirred)) - 1), 0).xyz;
}

@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let n = textureDimensions(stirred).x;
  let h = 2.0 * SPAN / f32(n);
  let c = vec3i(id);
  let spread = at(c + vec3i(1, 0, 0)).x - at(c - vec3i(1, 0, 0)).x
    + at(c + vec3i(0, 1, 0)).y - at(c - vec3i(0, 1, 0)).y
    + at(c + vec3i(0, 0, 1)).z - at(c - vec3i(0, 0, 1)).z;
  excess[id.x + n * (id.y + n * id.z)] = spread * h * 0.5;
}
