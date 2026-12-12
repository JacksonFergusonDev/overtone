// Works out how much light reaches each part of the cloud through the dust in
// the way: from the glowing core, from a key light, and out to the camera.

@group(0) @binding(1) var<storage, read> crowd: array<u32>;
@group(0) @binding(2) var light: texture_storage_3d<rgba16float, write>;

override CELLS: u32 = 96u;

// Dust per cell, as a share of an even spread through the cloud's space.
fn dust(p: vec3f) -> f32 {
  let n = i32(CELLS);
  let c = vec3i(floor(to_uvw(p) * f32(n)));
  if (any(c < vec3i(0)) || any(c >= vec3i(n))) { return 0.0; }
  let cells = 4.19 / pow(2.0 * SPAN / f32(n), 3.0);
  return f32(crowd[c.x + n * (c.y + n * c.z)]) * cells / params.eye.w;
}

fn through(from_p: vec3f, dir: vec3f, reach: f32, start: f32) -> f32 {
  const STEPS: i32 = 12;
  let stride = reach / f32(STEPS);
  var sum = 0.0;
  for (var i = 0; i < STEPS; i++) {
    sum += dust(from_p + dir * stride * (f32(i) + start));
  }
  return exp(-sum * stride * 1.05);
}

@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec3f(textureDimensions(light));
  let p = (vec3f(id) + 0.5) / size * 2.0 * SPAN - SPAN;
  let start = 0.35 + 0.5 * fract(52.98 * fract(dot(vec3f(id), vec3f(0.0671, 0.00584, 0.0371))));
  let r = length(p) + 1e-3;
  let core = through(p, -p / r, r, start) / (0.10 + r * r * 1.6);
  let key = through(p, normalize(params.right.xyz * -0.55 + params.up.xyz * 0.75 - params.forward.xyz * 0.25), 1.6, start);
  let eye = through(p, -params.forward.xyz, 2.0, start);
  var body = 0.0;
  let half_cell = SPAN / size.x;
  for (var i = 0u; i < 8u; i++) {
    let corner = vec3f(f32(i & 1u), f32((i >> 1u) & 1u), f32(i >> 2u)) - 0.5;
    body += dust(p + corner * half_cell * 1.4) / 8.0;
  }
  textureStore(light, id, vec4f(core, key, eye, body));
}
