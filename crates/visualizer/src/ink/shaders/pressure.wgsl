// Finds the pressure that evens the fluid out. Cells alternate like a
// checkerboard, so each half can use the other half's newest values.

@group(0) @binding(1) var<storage, read> excess: array<f32>;
@group(0) @binding(2) var<storage, read_write> pressure: array<f32>;

// Overshooting each correction gets there in far fewer rounds.
const OVERSHOOT: f32 = 1.85;

fn relax(id: vec3u, odd: u32) {
  let across = u32(params.cells.x);
  let down = u32(params.cells.y);
  let x = id.x * 2u + ((id.y + odd) & 1u);
  let i = x + across * id.y;
  var sum = 0.0;
  // Past the walls the pressure is 0, so fluid can leave.
  if (x > 0u) { sum += pressure[i - 1u]; }
  if (x < across - 1u) { sum += pressure[i + 1u]; }
  if (id.y > 0u) { sum += pressure[i - across]; }
  if (id.y < down - 1u) { sum += pressure[i + across]; }
  let old = pressure[i];
  pressure[i] = old + OVERSHOOT * ((sum - excess[i]) * 0.25 - old);
}

@compute @workgroup_size(8, 8)
fn even(@builtin(global_invocation_id) id: vec3u) {
  relax(id, 0u);
}

@compute @workgroup_size(8, 8)
fn odd(@builtin(global_invocation_id) id: vec3u) {
  relax(id, 1u);
}
