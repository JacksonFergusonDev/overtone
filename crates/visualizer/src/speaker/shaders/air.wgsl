// The air in the room, as specks of dust the key and rim lights catch. Each
// speck has a place it rests at, and the sound from every driver pushes it
// back and forth along the way the sound travels: out as a compression
// passes and back as the air thins behind it. Where the air is squeezed it
// holds more dust, so it scatters more light.
//
// The sound at a speck is the driver's own history from the moment it left,
// `r / speed` seconds ago, straight from the driver and off the floor. This
// is exact for sound in open air, which is all the room is.

@group(0) @binding(1) var<storage, read> history: array<vec2f>;
@group(0) @binding(2) var<storage, read> depth: array<f32>;
@group(0) @binding(3) var<storage, read_write> specks: array<atomic<u32>>;

// Matches motion.rs. The port, the last source, plays the subwoofer's sound.
const NEAR_FIELD: f32 = 0.3;
// The light sheet: a thin plane of light from above, through the middle of
// the drivers and out in front of them, as acoustics labs use to see sound in
// smoke. Half its brightness is this far from its middle.
const SHEET: f32 = 0.018;
const SHEET_REACH: f32 = 0.08;
const SHEET_LIGHT: f32 = 0.6;
// The room the dust fills.
const ROOM_LOW: vec3f = vec3f(-1.9, 0.004, -1.3);
const ROOM_HIGH: vec3f = vec3f(1.9, 1.85, 2.6);

// Driver `driver`'s air `seconds` ago: how far out it pushed (x) and how
// squeezed it was (y). Nothing before its history starts.
fn heard(driver: u32, seconds: f32) -> vec2f {
  let x = max(seconds - params.sound.z, 0.0) * params.sound.y;
  if (x >= f32(HISTORY - 1u)) { return vec2f(0.0); }
  let i = u32(x);
  let base = driver * HISTORY + i;
  return mix(history[base], history[base + 1u], x - f32(i));
}

// How strongly source `s` reaches a point r meters away, at `cosine` of the
// angle from straight ahead. As `Field::reach`.
fn reach(s: u32, r: f32, cosine: f32) -> f32 {
  let shape = params.shapes[s];
  let ahead = pow(max((1.0 + cosine) * 0.5, 1e-6), shape.y);
  let direction = shape.z + (1.0 - shape.z) * ahead;
  return direction * NEAR_FIELD / (r + NEAR_FIELD) * exp(-r * shape.w);
}

// Light scattered toward the eye by dust: forward scattering, brightest
// looking toward the light.
fn phase(c: f32) -> f32 {
  let g = 0.45;
  return (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * c, 1.5) / (4.0 * PI);
}

fn random(state: ptr<function, u32>) -> f32 {
  *state = hash(*state);
  return f32(*state >> 8u) / 16777216.0;
}

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let i = id.x;
  if (i >= u32(params.eye.w)) { return; }
  let seed = i * 7u + 3u;
  var rest = mix(ROOM_LOW, ROOM_HIGH, vec3f(unit(seed), unit(seed + 1u), unit(seed + 2u)));
  // Three quarters of the dust is where the light sheet can catch it.
  if ((i & 3u) != 0u) {
    rest.x = (unit(seed + 6u) - 0.5) * 2.0 * SHEET_REACH;
    rest.z = mix(FRONT + 0.01, ROOM_HIGH.z, unit(seed + 2u));
  }
  // No dust inside the cabinet.
  if (all(abs(rest.xz) < vec2f(0.215, 0.245)) && rest.y < 1.1) { return; }
  let own = unit(seed + 3u);
  // Dust drifts slowly on the room's own air.
  let time = params.time.x;
  let rate = (0.04 + 0.08 * unit(seed + 4u)) * TAU;
  let turn = unit(seed + 5u) * TAU;
  let place = rest + vec3f(sin(time * rate + turn), sin(time * rate * 0.83 + turn * 1.7), sin(time * rate * 0.71 + turn * 2.3)) * 0.02;

  var state = hash(i ^ (u32(params.time.z) * 0x9e3779b9u));
  // Anywhere within the last sixtieth of a second, for motion blur.
  let shutter = random(&state) * min(params.time.y, 1.0 / 60.0);
  var moved = vec3f(0.0);
  var squeezed = 0.0;
  var fronts = 0.0;
  for (var s = 0u; s < SOURCES; s++) {
    let source = params.sources[s];
    for (var bounce = 0u; bounce < 2u; bounce++) {
      let origin = select(source.xyz, source.xyz * vec3f(1.0, -1.0, 1.0), bounce == 1u);
      let away = place - origin;
      let r = max(length(away), 0.02);
      let out = away / r;
      let air = heard(select(s, 0u, s == 3u), r / params.sound.x + shutter);
      let strength = reach(s, r, out.z) * select(1.0, params.sound.w, bounce == 1u);
      moved += out * (air.x * strength * source.w);
      squeezed += air.y * strength * params.shapes[s].x;
      // Where this source's compression peaks: a thin front.
      let size = length(air);
      let peak = pow(max(air.y / max(size, 1e-4), 0.0), 24.0);
      fronts += sqrt(size * strength) * peak * params.shapes[s].x;
    }
  }
  let p = place + moved;

  let from_eye = p - params.eye.xyz;
  let ahead = dot(from_eye, params.forward.xyz);
  if (ahead < 0.12) { return; }
  let distance = length(from_eye);
  let at = vec2f(dot(from_eye, params.right.xyz), dot(from_eye, params.up.xyz)) * params.right.w / ahead;
  let height = params.size.y;
  let blur = abs(blur_at(distance, 0.02)) * height + 0.45;
  let spin = random(&state) * TAU;
  let spread = sqrt(random(&state)) * blur;
  let pixel = vec2i(floor(vec2f(params.size.x * 0.5 + at.x * height * 0.5, height * (0.5 - at.y * 0.5)) + vec2f(cos(spin), sin(spin)) * spread));
  if (any(pixel < vec2i(0)) || any(pixel >= vec2i(params.size.xy))) { return; }
  let cell = u32(pixel.x) + u32(pixel.y) * u32(params.size.x);
  // Hidden behind the speaker or under the floor.
  if (distance > depth[cell] + 0.01) { return; }

  let view = from_eye / distance;
  let to_key = params.key.xyz - p;
  let to_rim = params.rim.xyz - p;
  let key_d2 = max(dot(to_key, to_key), 0.3);
  let rim_d2 = max(dot(to_rim, to_rim), 0.3);
  var color = params.key_color.xyz / key_d2 * phase(dot(view, to_key * inverseSqrt(key_d2)))
    + params.rim_color.xyz / rim_d2 * phase(dot(view, to_rim * inverseSqrt(rim_d2)));
  // The sheet's light, in the key light's color.
  let tone = params.key_color.xyz / max(max(params.key_color.x, params.key_color.y), max(params.key_color.z, 1e-3));
  let sheet = exp(-p.x * p.x / (SHEET * SHEET) * 0.69) * step(FRONT, p.z) * SHEET_LIGHT;
  color = (color + tone * sheet) * (0.35 + 0.65 * own * own);
  // Squeezed air holds more dust, thinned air less, and the dust is lit
  // brightest where each wave's compression peaks, so its fronts read as
  // thin shells moving out from the driver.
  color *= 0.05 * clamp(1.0 + 1.4 * squeezed, 0.1, 2.5) + 2.4 * fronts;
  // The room fades out toward its walls and right in front of the lens.
  let edge = min(rest - ROOM_LOW, ROOM_HIGH - rest);
  color *= smoothstep(0.0, 0.45, min(min(edge.x, edge.z), ROOM_HIGH.y - rest.y + 0.2)) * smoothstep(0.12, 0.5, ahead);
  color *= params.time.w;

  let sum = vec3u(min(color, vec3f(4000.0)) * 1024.0 + vec3f(random(&state), random(&state), random(&state)));
  let index = 3u * cell;
  if (sum.x > 0u) { atomicAdd(&specks[index], sum.x); }
  if (sum.y > 0u) { atomicAdd(&specks[index + 1u], sum.y); }
  if (sum.z > 0u) { atomicAdd(&specks[index + 2u], sum.z); }
}
