// Finds the pressure that evens the fluid out. Cells alternate like a
// checkerboard, so each half can use the other half's newest values.

@group(0) @binding(0) var<storage, read> excess: array<f32>;
@group(0) @binding(1) var<storage, read_write> pressure: array<f32>;

override ACROSS: u32 = 256u;
override DOWN: u32 = 256u;
// Overshooting each correction gets there in far fewer rounds.
const OVERSHOOT: f32 = 1.85;

fn relax(id: vec3u, odd: u32) {
  let x = id.x * 2u + ((id.y + odd) & 1u);
  let i = x + ACROSS * id.y;
  var sum = 0.0;
  // Past the walls the pressure is 0, so fluid can leave.
  if (x > 0u) { sum += pressure[i - 1u]; }
  if (x < ACROSS - 1u) { sum += pressure[i + 1u]; }
  if (id.y > 0u) { sum += pressure[i - ACROSS]; }
  if (id.y < DOWN - 1u) { sum += pressure[i + ACROSS]; }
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
