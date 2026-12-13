// Takes the pressure's push off the fluid, leaving it evenly spread.

@group(0) @binding(0) var stirred: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> pressure: array<f32>;
@group(0) @binding(2) var velocity: texture_storage_2d<rgba16float, write>;

fn at(c: vec2i, n: vec2i) -> f32 {
  if (any(c < vec2i(0)) || any(c >= n)) { return 0.0; }
  return pressure[c.x + n.x * c.y];
}
fn flow_at(c: vec2i, n: vec2i) -> vec2f {
  return textureLoad(stirred, clamp(c, vec2i(0), n - 1), 0).xy;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let n = vec2i(textureDimensions(stirred));
  let c = vec2i(id.xy);
  let slope = vec2f(
    at(c + vec2i(1, 0), n) - at(c - vec2i(1, 0), n),
    at(c + vec2i(0, 1), n) - at(c - vec2i(0, 1), n)) * 0.5;
  // The solve can't see neighbors that drift apart in alternating steps, which
  // shows up as fine stripes. A light blur removes just those.
  let around = flow_at(c + vec2i(1, 0), n) + flow_at(c - vec2i(1, 0), n) + flow_at(c + vec2i(0, 1), n) + flow_at(c - vec2i(0, 1), n);
  let v = mix(flow_at(c, n), around * 0.25, 0.05);
  textureStore(velocity, c, vec4f(v - slope, 0.0, 0.0));
}
