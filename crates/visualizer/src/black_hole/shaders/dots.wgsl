// Where every particle's light arrives this frame, and how it looks. Each
// is worked out once here, and the four corners of its dot read it.
fn hash1(n: f32) -> f32 {
  return fract(sin(n) * 43758.5453);
}
fn on_sphere(a: f32, b: f32) -> vec3f {
  let z = a * 2.0 - 1.0;
  return vec3f(sqrt(max(0.0, 1.0 - z * z)) * vec2f(cos(b * TAU), sin(b * TAU)), z);
}
// A bell curve from two uniform numbers.
fn bell(a: f32, b: f32) -> f32 {
  return sqrt(-2.0 * log(max(a, 1e-4))) * cos(b * TAU);
}
fn scramble(v: u32) -> u32 {
  let state = v * 747796405u + 2891336453u;
  let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
  return (word >> 22u) ^ word;
}
// Four random numbers from 0 to 1 that stay with a particle, the same in
// every layer as on the page.
fn seed_of(i: u32) -> vec4f {
  let a = scramble(i);
  let b = scramble(a);
  let c = scramble(b);
  let d = scramble(c);
  return vec4f(vec4u(a, b, c, d) >> vec4u(8u)) / 16777216.0;
}
// Draws a particle where its bent light arrives. Every particle has a second
// image, seen around the far side of the hole.
fn emit(p: vec3f, light_in: vec3f, size: f32, second: bool) -> Dot {
  let r = length(p);
  let flat_length = length(p.xy);
  if (r < 2.15 || max(max(light_in.r, light_in.g), light_in.b) < 0.0005) { return HIDDEN; }
  var angle = atan2(flat_length, p.z);
  var away = select(vec2f(1.0, 0.0), p.xy / flat_length, flat_length > 1e-4);
  if (second) {
    angle = TAU - angle;
    away = -away;
  }
  let lookup = vec2f(
    (angle / TAU * (IMAGE_ANGLES - 1.0) + 0.5) / IMAGE_ANGLES,
    (sqrt(2.0 / r) * (IMAGE_DEPTHS - 1.0) + 0.5) / IMAGE_DEPTHS);
  let b = r * textureSampleLevel(images, smooth_clamp, lookup, 0.0).r;
  let sine = b / MAX_B;
  if (sine > 0.93) { return HIDDEN; }
  let near = length(p - vec3f(0.0, 0.0, CAMERA)) / CAMERA;
  if (near < 0.12) { return HIDDEN; }

  let side = min(params.size.x, params.size.y);
  let unit = side / 1080.0;
  let sharp = size * unit / near;
  let blur = abs(1.0 / near - 1.0) * params.time.w * side;
  let wide = min(sqrt(sharp * sharp + blur * blur), 40.0 * unit);
  let drawn = max(wide, 1.35);
  let at = away * sine / sqrt(1.0 - sine * sine) * LENS * params.mood.y;
  return Dot(
    at * 2.0 * side / params.size.xy,
    drawn,
    smoothstep(4.0, 12.0, drawn),
    light_in * params.secondary.w * (sharp * sharp) / (drawn * drawn),
    0.0);
}

// Hats, and grain for the gas: motes on real orbits. Each lives for a few
// turns, sinking toward the hole, so builds can drag the whole disk in.
fn motes(i: u32) -> Dot {
  let seed = seed_of(i);
  let a = disk_a();
  let c = disk_c();
  let axis = params.axis.xyz;
  let life = params.mood.x * (2.2 + 1.6 * seed.w) + seed.z;
  let lap = floor(life);
  let age = fract(life);
  let birth = hash1(seed.x * 91.7 + lap * 1.31);
  let r0 = 5.8 * exp(birth * 1.42);
  let r = mix(r0, max(r0 * 0.62, 3.6), age * age);
  let around = seed.y * TAU + lap * 2.4 + params.axis.w * orbit_rate(r0) * (1.0 + 0.25 * age);
  let hit = shock(r, around);
  let height = hit.height + bell(fract(seed.x * 331.0), fract(seed.w * 127.0)) * 0.030 * r * (0.7 + bass_at(r).x);
  let p = r * (cos(around) * a + sin(around) * c) + height * axis;

  let along = normalize(cross(axis, p));
  let toward = dot(along, normalize(vec3f(0.0, 0.0, CAMERA) - p)) / sqrt(max(r - 2.0, 1.5));
  let shift = 1.0 / (1.0 - toward * 0.82);
  let heat = pow(INNER / max(r, INNER), 0.8) * shift;
  let grain = fract(seed.y * 173.0);
  let front = exp(-square((r - drop_front()) * 0.28)) * drop_fade();
  var level = (0.05 + 0.30 * heat * heat) * (0.4 + params.mood.z * 0.6) * shift * shift;
  level *= (1.0 - params.glow.x * 0.45) * (1.0 - 0.85 * smoothstep(14.0, 22.0, r));
  level += hit.crest.x * 2.6 + front * 2.0 + params.mood.w * 0.22;
  let fade = smoothstep(0.0, 0.12, age) * (1.0 - smoothstep(0.8, 1.0, age));

  var spark = 0.0;
  for (var k = 0u; k < 4u; k++) {
    let glint = params.glints[k];
    if (glint.y > 0.0) { spark += step(0.988, hash1(seed.y * 917.0 + glint.x)) * glint.y; }
  }
  var light = glow(heat * 0.8 + hit.crest.x * 0.5 + front * 0.5) * level * (0.25 + 1.5 * grain * grain);
  light += pale_tone() * spark * exp(-log(r / INNER) * 1.1) * (2.0 + 22.0 * grain * grain * grain);
  light *= fade * mix(1.0, 0.35, smoothstep(13.0, 21.0, r));
  return emit(p, light, 1.5 + spark * 0.5, fract(seed.w * 4.0) < 0.22);
}

// Downbeats: two jets along the axis, wound tight by the spinning disk. Each
// downbeat sends a knot up them.
fn jets(i: u32) -> Dot {
  let seed = seed_of(i);
  let a = disk_a();
  let c = disk_c();
  let time = params.time.x;
  let end = select(-1.0, 1.0, seed.w < 0.5);
  let run = fract(seed.x + time * (0.22 + 0.20 * seed.y));
  let reach = 2.6 + 30.0 * run * run;
  let spread = fract(seed.y * 71.0);
  var wind = seed.z * TAU + log(reach) * 2.6 - params.axis.w * 1.4;
  // Matter gathers on two loose strands wound around the core.
  wind -= 0.42 * sin(2.0 * seed.z * TAU);
  var width = (0.10 + reach * 0.058) * (0.06 + spread * spread);
  width *= 1.0 + params.glow.z * 0.22;
  var p = end * params.axis.xyz * reach + width * (cos(wind) * a + sin(wind) * c);
  p += (vec3f(noise3(p * 0.03 + time * 0.02), noise3(p * 0.03 + 0.4), noise3(p * 0.03 + 0.7)) - 0.5) * reach * (0.02 + 0.16 * spread);

  let knot = exp(-square((reach - 2.0 - params.glow.w * 38.0) * 0.20) - params.glow.w * 1.3);
  let tone = spectrum(clamp(run * 0.85 + 0.04, 0.0, 0.95));
  let power = dot(vec3f(0.42, 1.0, 0.50), params.looks.xyz);
  let after = params.drop.y * exp(-params.drop.x / 5.0) * params.mood.z;
  var level = ((0.05 + tone * 0.30) * (0.35 + params.glow.z * 1.9) + knot * 2.0) * power;
  level += after * 0.55 * (0.3 + tone);
  level *= exp(-reach * 0.075) * smoothstep(2.6, 7.0, reach) * (1.0 - smoothstep(0.8, 1.0, run));
  level *= 1.0 - params.glow.x * 0.8;
  let tint = mix(hot_tone(), pale_tone(), clamp(0.95 - spread * 0.9 + knot * 0.4, 0.0, 1.0));
  return emit(p, tint * level * (0.35 + fract(seed.z * 53.0)), 1.6, fract(seed.w * 4.0) < 0.10);
}

// Snares and claps: magnetic loops snap off the disk. Their feet stay in the
// orbiting gas while the arch between them swells and tears.
fn flares(i: u32) -> Dot {
  let seed = seed_of(i);
  let slot = u32(min(floor(seed.w * 3.0), 2.0));
  let flare = params.flares[slot];
  if (flare.z < 0.002) { return HIDDEN; }
  let a = disk_a();
  let c = disk_c();
  let arc = floor(seed.x * 150.0);
  let site = floor(arc / 50.0);
  let age = flare.y;
  let r0 = 6.5 + 7.5 * hash1(site * 3.7 + flare.x) + 2.4 * (hash1(arc * 1.9 + flare.x) - 0.5);
  let base = hash1(site * 7.1 + flare.x * 1.7) * TAU + (hash1(arc * 2.3 + flare.x) - 0.5) * 0.22;
  let wide = 0.10 + 0.16 * hash1(arc * 5.1 + flare.x);
  let along = seed.y * 2.0 - 1.0;
  let grown = 1.0 - exp(-age * 5.0);
  let arch = 1.0 - along * along;
  let tall = r0 * (0.10 + 0.34 * hash1(arc * 8.3 + flare.x)) * (0.35 + grown);
  let torn = age * age * 5.0 * seed.z;

  let around = base + along * wide * (1.0 + age * 0.6) + age * 1.1 * orbit_rate(r0);
  let end = select(-1.0, 1.0, hash1(site * 9.7 + flare.x) < 0.65);
  let r = r0 + arch * tall * 0.35 + (fract(seed.z * 91.0) - 0.5) * 0.34;
  var p = r * (cos(around) * a + sin(around) * c) + end * params.axis.xyz * (arch * tall + torn * arch);
  p += (vec3f(noise3(p * 0.06), noise3(p * 0.06 + 0.37), noise3(p * 0.06 + 0.71)) - 0.5) * (0.9 + age * 7.0);

  let level = flare.z * (0.7 + 1.6 * exp(-age * 12.0)) * (0.35 + 0.8 * arch);
  let tint = mix(pale_tone(), hot_tone(), clamp(age * 2.2 + seed.z * 0.3, 0.0, 0.9));
  return emit(p, tint * level * (0.3 + 1.4 * seed.z * seed.z), 1.6, fract(seed.w * 12.0) < 0.2);
}

// The drop: the disk throws off a shell. It leaves mostly along the plane,
// folded into filaments, and hangs around the hole for several bars.
fn shell(i: u32) -> Dot {
  let seed = seed_of(i);
  let age = params.drop.x;
  let a = disk_a();
  let c = disk_c();
  var dir = on_sphere(seed.x, seed.y);
  let id = vec3f(params.drop.z * 0.137);
  // Pull particles toward the creases of a noise field to make filaments.
  var q = dir * 0.50 + id;
  for (var k = 0; k < 2; k++) {
    let middle = noise3(q);
    let slope = vec3f(noise3(q + vec3f(0.02, 0.0, 0.0)), noise3(q + vec3f(0.0, 0.02, 0.0)), noise3(q + vec3f(0.0, 0.0, 0.02))) - middle;
    let crease = middle - 0.5;
    dir = normalize(dir - slope * sign(crease) * min(abs(crease) * 14.0, 1.6) * min(age * 1.6, 1.0));
    q = dir * 0.50 + id;
  }
  let depth = noise3(dir * 0.8 + id * 1.7);
  let polar = abs(dir.z);
  var spread = 4.0 + (19.0 * (1.0 - exp(-age * 0.9)) + age * 0.6)
    * (0.40 + depth * 0.95 + (fract(seed.z * 37.0) - 0.5) * (0.05 + 0.4 * seed.w * seed.w));
  spread *= 1.0 - 0.25 * polar;
  let turn = age * 1.6 * orbit_rate(max(spread, INNER)) + atan2(dir.y, dir.x);
  let flatness = sqrt(max(1.0 - dir.z * dir.z, 0.0));
  let p = spread * (flatness * (cos(turn) * a + sin(turn) * c) + dir.z * params.axis.xyz);

  let level = params.drop.y * (exp(-age / 3.6) * 0.34 + exp(-age * 3.2) * 0.8) * smoothstep(0.0, 0.05, age);
  let heat = exp(-age * 1.3) * 0.7 + 0.45 * (1.0 - smoothstep(0.3, 0.75, depth)) + 0.1;
  return emit(p, glow(heat) * level * (0.3 + 1.4 * fract(seed.w * 211.0)), 1.6, fract(seed.w * 4.0) < 0.18);
}

// Distant dust behind the hole, smeared into arcs where its light bends.
fn dust(i: u32) -> Dot {
  let seed = seed_of(i);
  var dir = on_sphere(seed.x, seed.y);
  dir.z = -abs(dir.z);
  var p = dir * mix(26.0, 90.0, seed.z);
  let turn = params.time.x * 0.006;
  p = vec3f(cos(turn) * p.x + sin(turn) * p.z, p.y, -sin(turn) * p.x + cos(turn) * p.z);
  let drive = params.mood.z;
  let voice = max(params.primary.w * 0.85, params.looks.w * (1.0 - drive) * 0.6);
  var level = (0.10 + voice * 0.8) * (0.2 + 1.6 * pow(seed.w, 10.0));
  level *= 1.0 - params.glow.x * 0.6;
  return emit(p, mix(deep_tone(), pale_tone(), 0.45 + 0.4 * seed.w) * level, 3.2, fract(seed.x * 57.0) < 0.5);
}

@group(1) @binding(0) var<storage, read_write> dots: array<Dot>;

// One entry for each layer, each filling its own stretch of `dots`.
fn in_layer(layer: u32, i: u32) -> bool {
  return i < u32(params.layers[layer].y);
}
fn slot(layer: u32, i: u32) -> u32 {
  return u32(params.layers[layer].x) + i;
}

@compute @workgroup_size(64)
fn place_motes(@builtin(global_invocation_id) id: vec3u) {
  if (in_layer(0u, id.x)) { dots[slot(0u, id.x)] = motes(id.x); }
}
@compute @workgroup_size(64)
fn place_jets(@builtin(global_invocation_id) id: vec3u) {
  if (in_layer(1u, id.x)) { dots[slot(1u, id.x)] = jets(id.x); }
}
@compute @workgroup_size(64)
fn place_flares(@builtin(global_invocation_id) id: vec3u) {
  if (in_layer(2u, id.x)) { dots[slot(2u, id.x)] = flares(id.x); }
}
@compute @workgroup_size(64)
fn place_shell(@builtin(global_invocation_id) id: vec3u) {
  if (in_layer(3u, id.x)) { dots[slot(3u, id.x)] = shell(id.x); }
}
@compute @workgroup_size(64)
fn place_dust(@builtin(global_invocation_id) id: vec3u) {
  if (in_layer(4u, id.x)) { dots[slot(4u, id.x)] = dust(id.x); }
}
