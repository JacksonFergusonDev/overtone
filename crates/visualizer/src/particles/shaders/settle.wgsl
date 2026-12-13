// Takes the pressure's push off the fluid, leaving it evenly spread.

@group(0) @binding(1) var stirred: texture_3d<f32>;
@group(0) @binding(2) var<storage, read> pressure: array<f32>;
@group(0) @binding(3) var velocity: texture_storage_3d<rgba16float, write>;

fn at(c: vec3i, n: i32) -> f32 {
  if (any(c < vec3i(0)) || any(c >= vec3i(n))) { return 0.0; }
  return pressure[c.x + n * (c.y + n * c.z)];
}

@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let n = i32(textureDimensions(stirred).x);
  let h = 2.0 * SPAN / f32(n);
  let c = vec3i(id);
  let slope = vec3f(
    at(c + vec3i(1, 0, 0), n) - at(c - vec3i(1, 0, 0), n),
    at(c + vec3i(0, 1, 0), n) - at(c - vec3i(0, 1, 0), n),
    at(c + vec3i(0, 0, 1), n) - at(c - vec3i(0, 0, 1), n)) / (2.0 * h);
  // The solve can't see neighbors that drift apart in alternating steps, which
  // shows up as fine stripes. A light blur removes just those.
  let last = vec3i(n - 1);
  let around = textureLoad(stirred, min(c + vec3i(1, 0, 0), last), 0).xyz
    + textureLoad(stirred, max(c - vec3i(1, 0, 0), vec3i(0)), 0).xyz
    + textureLoad(stirred, min(c + vec3i(0, 1, 0), last), 0).xyz
    + textureLoad(stirred, max(c - vec3i(0, 1, 0), vec3i(0)), 0).xyz
    + textureLoad(stirred, min(c + vec3i(0, 0, 1), last), 0).xyz
    + textureLoad(stirred, max(c - vec3i(0, 0, 1), vec3i(0)), 0).xyz;
  let v = mix(textureLoad(stirred, c, 0).xyz, around / 6.0, 0.04);
  textureStore(velocity, c, vec4f(v - slope, 0.0));
}
