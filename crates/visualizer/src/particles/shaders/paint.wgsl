// The colors, shared by the particles and the haze.

// How much of each look's colors to use. Set this before the rest.
var<private> tint: array<f32, 5>;

fn by_look(cloud: vec3f, knot: vec3f, galaxy: vec3f, sphere: vec3f, cube: vec3f) -> vec3f {
  return cloud * tint[0] + knot * tint[1] + galaxy * tint[2] + sphere * tint[3] + cube * tint[4];
}

// The dye runs through three tones and around again.
fn dye(phase: f32) -> vec3f {
  let deep = by_look(vec3f(0.03, 0.20, 0.42), vec3f(0.30, 0.03, 0.34), vec3f(0.02, 0.10, 0.46), vec3f(0.42, 0.10, 0.01), vec3f(0.02, 0.12, 0.30));
  let body = by_look(vec3f(0.00, 0.50, 0.62), vec3f(0.75, 0.10, 0.38), vec3f(0.16, 0.36, 0.95), vec3f(1.00, 0.52, 0.10), vec3f(0.12, 0.72, 0.95));
  let edge = by_look(vec3f(0.98, 0.24, 0.05), vec3f(0.18, 0.16, 0.85), vec3f(0.85, 0.22, 0.62), vec3f(0.04, 0.55, 0.42), vec3f(0.95, 0.08, 0.14));
  let x = fract(phase) * 3.0;
  let a = smoothstep(0.0, 1.0, min(x, 1.0));
  let b = smoothstep(0.0, 1.0, clamp(x - 1.0, 0.0, 1.0));
  let c = smoothstep(0.0, 1.0, clamp(x - 2.0, 0.0, 1.0));
  return mix(mix(mix(deep, body, a), edge, b), deep, c);
}

fn ember(heat: f32) -> vec3f {
  let warm = by_look(vec3f(1.0, 0.34, 0.07), vec3f(1.0, 0.16, 0.30), vec3f(1.0, 0.42, 0.16), vec3f(1.0, 0.50, 0.12), vec3f(1.0, 0.20, 0.10));
  let pale = by_look(vec3f(1.0, 0.84, 0.62), vec3f(1.0, 0.80, 0.86), vec3f(0.86, 0.92, 1.0), vec3f(1.0, 0.92, 0.74), vec3f(0.90, 0.96, 1.0));
  return mix(warm, pale, smoothstep(0.8, 2.2, heat) * 0.8) * heat;
}

fn core_light() -> vec3f {
  // Close to white: strongly colored light on dye of the opposite color is grey.
  let tone = by_look(vec3f(1.0, 0.80, 0.62), vec3f(1.0, 0.66, 0.78), vec3f(1.0, 0.86, 0.76), vec3f(1.0, 0.84, 0.62), vec3f(0.90, 0.96, 1.0));
  let flash = params.drop.y * exp(-params.drop.x * 2.4) * 5.0;
  let power = 0.10 + params.bass.x * params.bass.x * 1.15 + params.mood.x * 0.12
    + params.mood.y * params.mood.y * 1.6 + flash;
  return tone * power;
}

fn key_light() -> vec3f {
  let tone = by_look(vec3f(0.80, 0.93, 1.0), vec3f(0.82, 0.84, 1.0), vec3f(0.82, 0.92, 1.0), vec3f(1.0, 0.93, 0.84), vec3f(0.84, 0.95, 1.0));
  return tone * (0.30 + 0.55 * params.mood.w + 0.35 * params.drop.z + 0.30 * params.bass.w)
    * (1.0 - 0.88 * params.mood.z);
}
