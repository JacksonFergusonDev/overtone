// The looks with a fixed structure. Every particle has a place in the shape
// and is pulled back to it, so the shape bends with the music but holds.

// Turns a point in the shape's own frame into one in the scene.
fn place(p: vec3f) -> vec3f {
  return (params.frame_x.xyz * p.x + params.axis.xyz * p.y + params.frame_z.xyz * p.z) * params.looks.w;
}
fn unplace(p: vec3f) -> vec3f {
  return vec3f(dot(p, params.frame_x.xyz), dot(p, params.axis.xyz), dot(p, params.frame_z.xyz)) / params.looks.w;
}

// A spot is one of 65,536 seats. Particles that share one spread out around it.
fn seat_number(seat: u32, i: u32, salt: u32, spread: f32) -> f32 {
  return fract(f32(scramble(seat * 8u + salt) >> 8u) / 16777216.0
    + f32(scramble(i * 8u + salt) >> 8u) / 16777216.0 * spread);
}

// A rope of six threads, tied into a different knot for each variation.
fn knot(seat: u32, along: f32) -> vec3f {
  var ties = array<vec2f, 4>(vec2f(2.0, 3.0), vec2f(3.0, 4.0), vec2f(2.0, 5.0), vec2f(3.0, 5.0));
  let tie = ties[u32(params.forms.w) % 4u];
  let s = fract(along + params.time.x * 0.012) * TAU;
  let around = vec3f(cos(tie.x * s), 0.0, sin(tie.x * s));
  let across = vec3f(-around.z, 0.0, around.x);
  let wide = 0.69 + 0.29 * cos(tie.y * s);
  let center = around * wide + vec3f(0.0, 0.29 * sin(tie.y * s), 0.0);
  let forward = normalize(across * wide * tie.x - around * 0.29 * tie.y * sin(tie.y * s)
    + vec3f(0.0, 0.29 * tie.y * cos(tie.y * s), 0.0));
  let out = around * cos(tie.y * s) + vec3f(0.0, sin(tie.y * s), 0.0);
  let side = cross(forward, out);
  // Bass runs along the rope as bulges.
  let bulge = pow(0.5 + 0.5 * cos(4.0 * s - params.bass.z * 1.5), 5.0) * params.bass.x;
  let turn = f32(seat % 6u) * TAU / 6.0 + s * 11.0 - params.time.x * 0.5;
  return center + (out * cos(turn) + side * sin(turn)) * (0.062 + 0.085 * bulge);
}

// The lines where a ringing sphere stands still, where sand would gather.
// Six axes, those of a 20-sided die, give the pattern its symmetry.
fn still_lines(p: vec3f, inner: bool) -> vec3f {
  // With fewer than 6 waves no part of the sphere stands still.
  let n = max(params.pattern.x * select(1.0, 0.62, inner), 6.5);
  var d = normalize(p + vec3f(1e-5));
  var axes = array<vec3f, 6>(
    vec3f(0.0, 0.5257, 0.8507), vec3f(0.0, -0.5257, 0.8507), vec3f(0.5257, 0.8507, 0.0),
    vec3f(-0.5257, 0.8507, 0.0), vec3f(0.8507, 0.0, 0.5257), vec3f(0.8507, 0.0, -0.5257));
  // Bass widens the rings. The inner sphere has few, so it would lose them.
  var height = 0.35 - select(0.9, 0.2, inner) * params.bass.x;
  var slope = vec3f(0.0);
  for (var j = 0; j < 6; j++) {
    let x = n * dot(d, axes[j]);
    height += cos(x);
    slope -= axes[j] * n * sin(x);
  }
  slope -= d * dot(slope, d);
  let shift = -slope * height / (dot(slope, slope) + n * n * 0.12);
  d = normalize(d + shift * min(1.0, 0.16 / (length(shift) + 1e-5)));
  return d * select(1.02, 0.5, inner);
}

// A cube with a fourth dimension, turning through it. Later variations add
// finer grids across its faces.
fn hypercube(seat: u32, along: f32) -> vec3f {
  let pick = scramble(seat * 5u + 3u);
  let run = pick % 4u;                         // the axis this line follows
  let step = (run + 1u + (pick >> 3u) % 3u) % 4u;  // the axis the lines repeat on
  var p = vec4f(
    select(-0.5, 0.5, (pick & 64u) != 0u), select(-0.5, 0.5, (pick & 128u) != 0u),
    select(-0.5, 0.5, (pick & 256u) != 0u), select(-0.5, 0.5, (pick & 512u) != 0u));
  // Masks rather than `p[run] = ...`: FXC (Direct3D 12) can't write a vector
  // component chosen at run time.
  let axes = vec4u(0u, 1u, 2u, 3u);
  p = select(p, vec4f(along - 0.5), axes == vec4u(run));
  let lines = 1u + u32(params.forms.w) % 4u;
  if ((pick >> 12u) % 100u < 42u) {
    p = select(p, vec4f(f32((pick >> 20u) % (lines + 1u)) / f32(lines) - 0.5), axes == vec4u(step));
  }
  let a = params.pattern.y;
  let b = params.pattern.y * 0.5 + params.time.x * 0.11;
  let xw = vec2f(p.x * cos(a) - p.w * sin(a), p.x * sin(a) + p.w * cos(a));
  let yw = vec2f(p.y * cos(b) - xw.y * sin(b), p.y * sin(b) + xw.y * cos(b));
  return vec3f(xw.x, yw.x, p.z) * 2.3 / (2.1 - yw.y);
}

fn is_structured(look: u32) -> bool {
  return look == 1u || look > 2u;
}

// Where particle `i`, now at `p`, belongs in a structured look.
fn belongs(i: u32, look: u32, seat: u32, p: vec3f) -> vec3f {
  let own = vec3f(hash1(f32(i % 8089u) * 0.37), hash1(f32(i % 9973u) * 0.53), hash1(f32(i % 7919u) * 0.71)) - 0.5;
  var at: vec3f;
  if (look == 1u) {
    at = knot(seat, seat_number(seat, i, 0u, 0.0002));
  } else if (look == 3u) {
    at = still_lines(unplace(p), i % 3u == 2u);
  } else {
    at = hypercube(seat, seat_number(seat, i, 0u, 0.002));
  }
  // Dense in the middle of each line, with a soft edge.
  return place(at + own * dot(own, own) * 0.10);
}
