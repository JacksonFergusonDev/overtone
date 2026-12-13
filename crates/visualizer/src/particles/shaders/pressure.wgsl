// Finds the pressure that evens the fluid out. Cells alternate like a
// checkerboard, so each half can use the other half's newest values.

@group(0) @binding(1) var<storage, read> excess: array<f32>;
@group(0) @binding(2) var<storage, read_write> pressure: array<f32>;

override CELLS: u32 = 96u;
// Overshooting each correction gets there in far fewer rounds.
const OVERSHOOT: f32 = 1.72;

fn relax(id: vec3u, odd: u32) {
  let n = CELLS;
  let cell = vec3u(id.x * 2u + ((id.y + id.z + odd) & 1u), id.y, id.z);
  let i = cell.x + n * (cell.y + n * cell.z);
  var sum = 0.0;
  // Past the walls the pressure is 0, so fluid can leave.
  if (cell.x > 0u) { sum += pressure[i - 1u]; }
  if (cell.x < n - 1u) { sum += pressure[i + 1u]; }
  if (cell.y > 0u) { sum += pressure[i - n]; }
  if (cell.y < n - 1u) { sum += pressure[i + n]; }
  if (cell.z > 0u) { sum += pressure[i - n * n]; }
  if (cell.z < n - 1u) { sum += pressure[i + n * n]; }
  let old = pressure[i];
  pressure[i] = old + OVERSHOOT * ((sum - excess[i]) / 6.0 - old);
}

@compute @workgroup_size(4, 4, 4)
fn even(@builtin(global_invocation_id) id: vec3u) {
  relax(id, 0u);
}

@compute @workgroup_size(4, 4, 4)
fn odd(@builtin(global_invocation_id) id: vec3u) {
  relax(id, 1u);
}
