// How much fluid piles up in each cell, for the pressure solve to spread.

@group(0) @binding(0) var stirred: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> excess: array<f32>;

fn at(c: vec2i) -> vec2f {
  return textureLoad(stirred, clamp(c, vec2i(0), vec2i(textureDimensions(stirred)) - 1), 0).xy;
}

// In cells rather than units, so the pressure is in cells per second too.
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let c = vec2i(id.xy);
  let spread = at(c + vec2i(1, 0)).x - at(c - vec2i(1, 0)).x + at(c + vec2i(0, 1)).y - at(c - vec2i(0, 1)).y;
  excess[id.x + textureDimensions(stirred).x * id.y] = spread * 0.5;
}
