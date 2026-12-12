// Moves the fluid along with itself, then lets the music push it.

@group(0) @binding(1) var velocity: texture_3d<f32>;
@group(0) @binding(2) var curl: texture_3d<f32>;
@group(0) @binding(3) var smooth_clamp: sampler;
@group(0) @binding(4) var stirred: texture_storage_3d<rgba16float, write>;

// Where each look wants the fluid to go when nothing else pushes it.
fn current(p: vec3f, t: f32) -> vec3f {
  let axis = params.axis.xyz;
  let height = dot(p, axis);
  let flat_p = p - axis * height;
  let r = max(length(flat_p), 1e-3);
  let around = cross(axis, flat_p) / r;
  let spin = params.axis.w;
  let reach = exp(-dot(p, p) * 0.45);

  // A slow roil, turning faster toward the middle.
  // A drop leaves it churning for a while.
  let churn = 1.0 + 3.0 * params.drop.y * exp(-params.drop.x / 1.4);
  let roil = churn * (swirls(p * 2.6, t * 0.5) * (0.17 + 0.16 * params.mood.w)
    + swirls(p.yzx * 5.1 + 2.0, -t * 0.7) * (0.05 + 0.10 * params.bass.w));
  let ball = around * spin * r * 1.5 * reach + roil;
  // A smoke ring that never stops turning through its own hole.
  let tube = vec2f(r - 0.86, height);
  let gap = length(tube) + 1e-3;
  let through = (flat_p / r * -tube.y + axis * tube.x) / gap * smoothstep(0.0, 0.3, gap) * exp(-gap * gap * 3.0);
  let ring = through * (0.75 + spin * 0.7) + around * spin * 0.55 * reach + roil * 0.55;
  // A galaxy: quick at the core, slower further out.
  let disk = around * spin * 1.7 * r / (0.22 + r * r) * exp(-height * height * 3.0) * exp(-r * r * 0.25)
    + roil * vec3f(0.5) - axis * height * 0.7;
  return ball * params.looks.x + ring * params.looks.y + disk * params.looks.z;
}

@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let cells = f32(textureDimensions(velocity).x);
  let h = 2.0 * SPAN / cells;
  let c = vec3i(id);
  let p = (vec3f(id) + 0.5) * h - SPAN;
  let dt = params.time.y;
  let t = params.time.x;

  // Step back along the flow and bring what was there, in two half steps.
  let here = textureLoad(velocity, c, 0).xyz + pour(p);
  let middle = textureSampleLevel(velocity, smooth_clamp, to_uvw(p - here * dt * 0.5), 0.0).xyz + pour(p - here * dt * 0.5);
  var v = textureSampleLevel(velocity, smooth_clamp, to_uvw(p - middle * dt), 0.0).xyz;
  v *= exp(-dt * 0.35);

  // The grid blurs small whirls away; spin them back up.
  let last = vec3i(textureDimensions(curl)) - 1;
  let slope = vec3f(
    textureLoad(curl, min(c + vec3i(1, 0, 0), last), 0).w - textureLoad(curl, max(c - vec3i(1, 0, 0), vec3i(0)), 0).w,
    textureLoad(curl, min(c + vec3i(0, 1, 0), last), 0).w - textureLoad(curl, max(c - vec3i(0, 1, 0), vec3i(0)), 0).w,
    textureLoad(curl, min(c + vec3i(0, 0, 1), last), 0).w - textureLoad(curl, max(c - vec3i(0, 0, 1), vec3i(0)), 0).w);
  let w = textureLoad(curl, c, 0).xyz;
  let calm = 1.0 - 0.8 * params.mood.y;
  v += cross(slope / (length(slope) + 1e-3), w) * h * dt * 7.0 * calm;

  v += (current(p, t) - v) * (1.0 - exp(-dt * (0.9 + 2.5 * params.mood.y)));

  // Bass: three whirlpools circling the core, wide for low notes.
  let axis = params.axis.xyz;
  let sides = beside(axis);
  let wide = mix(0.42, 0.20, params.bass.y);
  for (var i = 0u; i < 3u; i++) {
    let turn = params.bass.z + f32(i) * TAU / 3.0;
    let out = sides[0] * cos(turn) + sides[1] * sin(turn);
    let center = out * (0.62 * params.looks.w) + axis * 0.28 * sin(turn * 1.7 + f32(i));
    let tilt = normalize(out * 0.8 + axis * select(-1.0, 1.0, i == 1u));
    let d = p - center;
    v += cross(tilt, d) / wide * exp(-dot(d, d) / (wide * wide)) * params.bass.x * params.bass.x * 24.0 * dt;
  }

  // Claps: streams that break out of the cloud.
  for (var i = 0u; i < 3u; i++) {
    let jet = params.jets[i];
    if (jet.z <= 0.0) { continue; }
    for (var k = 0u; k < STREAMS; k++) {
      let dir = params.streams[i * STREAMS + k].xyz;
      let along = dot(p, dir);
      let off = p - dir * along - jet_sway(dir, along, jet.x, jet.y);
      let start = 0.45 * params.looks.w;
      let body = smoothstep(start - 0.15, start + 0.1, along) * (1.0 - smoothstep(start + 0.5, start + 0.8, along));
      v += dir * body * exp(-dot(off, off) / 0.012) * jet.z * 85.0 * dt;
    }
  }

  // Downbeats: a push along the axis each way, which rolls up into a ring.
  let height = dot(p, axis);
  let off_axis = p - axis * height;
  let puff = exp(-pow((abs(height) - 0.3) * 5.0, 2.0)) * exp(-pow(dot(off_axis, off_axis) / 0.11, 2.0));
  v += axis * sign(height) * puff * params.flow.y * 24.0 * dt;

  // Kicks leave a little of their push behind, uneven enough to swirl.
  for (var i = 0u; i < 6u; i++) {
    let wave = params.waves[i];
    if (wave.y < 0.01) { continue; }
    let d = p - params.origins[i].xyz;
    let r = length(d) + 1e-3;
    let x = (r - wave.x) / 0.2;
    v += d / r * exp(-x * x) * wave.y * lobes(d / r, i) * 10.0 * dt;
  }

  // Let go of the fluid before it meets the walls.
  let edge = max(max(abs(p.x), abs(p.y)), abs(p.z)) / SPAN;
  v *= 1.0 - smoothstep(0.82, 1.0, edge);
  let speed = length(v);
  v *= min(1.0, 9.0 / max(speed, 1e-3));
  textureStore(stirred, c, vec4f(v, 0.0));
}
