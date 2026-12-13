// Moves the particles. The fluid carries them; kick waves pass through them;
// and each lives a few seconds before it starts again on the cloud's surface.

struct Particle {
  place: vec4f,   // position, life left (1 to 0)
  motion: vec4f,  // velocity, heat
}

@group(0) @binding(1) var velocity: texture_3d<f32>;
@group(0) @binding(2) var smooth_clamp: sampler;
@group(0) @binding(3) var<storage, read_write> particles: array<Particle>;
@group(0) @binding(4) var<storage, read_write> crowd: array<atomic<u32>>;

override CELLS: u32 = 96u;

// New dust starts on thin sheets, which the fluid then stretches and folds.
// Filling the whole cloud evenly would hide the motion.
fn born(state: ptr<function, u32>, i: u32, look: u32, layer: f32) -> vec3f {
  let axis = params.axis.xyz;
  let sides = beside(axis);
  let a = random(state);
  let b = random(state);
  let thin = (random(state) - 0.5) * 0.02;
  var p: vec3f;
  if (look == 0u) {
    let dir = on_sphere(a, b);
    let folds = 0.10 * dot(swirls(dir * 3.4, params.time.x * 0.4 + layer * 9.0), vec3f(0.4));
    p = dir * (0.34 + 0.30 * layer + folds + thin);
  } else if (look != 2u) {
    // Straight into the structure. The sphere's lines take a few tries.
    p = on_sphere(a, b);
    for (var k = 0; k < select(1, 4, look == 3u); k++) { p = belongs(i, look, p); }
    return p;
  } else {
    // Arms, with some dust between them.
    let r = 0.14 + 1.15 * sqrt(a);
    let arm = floor(b * 3.0) * TAU / 3.0 + (fract(b * 3.0) - 0.5) * (0.35 + 0.9 * step(0.8, random(state)));
    let turn = arm - 2.1 * log(r + 0.1) + params.bass.z * 0.4;
    p = (sides[0] * cos(turn) + sides[1] * sin(turn)) * r + axis * (thin * 2.0 + (layer - 1.0) * 0.03);
  }
  return p * params.looks.w;
}

// A gentle pull on strays. It stays weak, because dust held back at a border
// piles up into a hard rim; strays mostly fade out and start again instead.
fn homing(p: vec3f, look: u32) -> vec3f {
  let size = params.looks.w;
  let r = length(p) + 1e-3;
  let ball = -p / r * max(0.0, r - 1.02 * size);
  let axis = params.axis.xyz;
  let height = dot(p, axis);
  let flat_p = p - axis * height;
  let disk = -axis * height * 0.8 - flat_p * max(0.0, 1.0 - 1.3 * size / (length(flat_p) + 1e-3));
  let home = select(ball, disk, look == 2u);
  // A build reels everything in; just after a drop, nothing is held back.
  let hold = 0.5 + 2.4 * params.mood.y;
  let free = params.drop.y * exp(-params.drop.x / 0.9);
  return home * hold * (1.0 - 0.85 * free) - p * 0.55 * params.mood.y;
}

// 0 within the shape of the look, growing outside it.
fn astray(p: vec3f, look: u32) -> f32 {
  let height = dot(p, params.axis.xyz);
  let r = length(p - params.axis.xyz * height);
  let round = smoothstep(0.9, 1.7, length(p));
  let disk = max(smoothstep(1.0, 1.7, r), smoothstep(0.15, 0.6, abs(height)));
  return select(round, disk, look == 2u);
}

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let i = id.x;
  if (i >= u32(params.eye.w)) { return; }
  let dt = max(params.time.y, 1e-4);
  var state = scramble(i ^ (u32(params.time.z) * 26699u));
  let trait_a = hash1(f32(i % 8191u) * 0.37 + 1.0);
  let layer = f32(i % 3u);
  let look = look_of(i);
  let structured = !is_loose(i) && (look == 1u || look > 2u);
  var step = dt;
  var dust = particles[i];
  let seconds = 2.2 + 3.8 * trait_a;
  dust.place.w -= dt / seconds;
  // Strays fade sooner, above all in a build. Just after a drop they may fly.
  let stray = astray(dust.place.xyz / params.looks.w, look);
  let wild = params.drop.y * exp(-params.drop.x / 1.5);
  if (!is_loose(i)) { dust.place.w -= dt * stray * (0.9 + params.mood.y) * (1.0 - 0.8 * wild); }

  if (dust.place.w <= 0.0 || params.time.z < 1.0) {
    let fresh = params.time.z < 1.0;
    var start = born(&state, i, look, layer);
    if (is_loose(i)) {
      start = on_sphere(random(&state), random(&state)) * mix(0.7, 2.1, sqrt(random(&state)));
    }
    dust.place = vec4f(start, select(1.0, random(&state), fresh));
    dust.motion = vec4f(0.0);
    // Starts at its own moment within the frame, or fast bursts show a line
    // for every frame.
    step *= random(&state);
  }

  var p = dust.place.xyz;
  var v = textureSampleLevel(velocity, smooth_clamp, to_uvw(p), 0.0).xyz + pour(p);
  // Detail finer than the grid, stronger where the fluid is already busy.
  let busy = 0.012 + 0.035 * min(length(v), 2.0) + 0.12 * params.flow.z;
  // Bent by a larger swirl, so it never lines up into stripes.
  let bent = p + swirls(p * 4.3 + vec3f(1.7, 0.0, 4.1), params.time.x * 0.6) * 0.16;
  v += swirls(bent * 14.0 + p.yzx * 3.0, params.time.x * 1.9) * 0.85 * busy * (1.0 - 0.7 * params.mood.y);
  if (structured) {
    // A drop breaks the grip, and the pieces find their way back. A few
    // particles barely hold on at any time, and trail off as wisps.
    let grip = params.forms.z * select(1.0, 0.05, trait_a > 0.93);
    v = mix(v, v * 0.4, min(grip, 1.0));
    v += (belongs(i, look, p) - p) * min(9.0 * grip, 0.5 / dt);
  } else if (!is_loose(i)) {
    v += homing(p, look);
  }

  var heat = dust.motion.w * exp(-dt * 2.1);
  for (var k = 0u; k < 3u; k++) {
    let jet = params.jets[k];
    if (jet.w <= 0.0) { continue; }
    for (var s = 0u; s < STREAMS; s++) {
      let dir = params.streams[k * STREAMS + s].xyz;
      let along = dot(p, dir);
      let aside = p - dir * along;
      if (along < 0.2 || dot(aside, aside) > 0.2) { continue; }
      let off = aside - jet_sway(dir, along, jet.x, jet.y);
      heat += smoothstep(0.2, 0.5, along) * exp(-dot(off, off) / 0.014) * jet.w * dt * 13.0;
    }
  }
  heat += params.drop.y * exp(-params.drop.x * 7.0) * dt * 12.0 * exp(-dot(p, p) * 1.2);
  heat += params.mood.y * params.mood.y * dt * 1.6 * exp(-dot(p, p) * 9.0);

  p += v * step;
  // Waves move fast enough to need finer steps than the rest.
  const PARTS: i32 = 3;
  let part = step / f32(PARTS);
  var pushed = vec3f(0.0);
  for (var k = 0u; k < 6u; k++) {
    let wave = params.waves[k];
    let from_start = p - params.origins[k].xyz;
    let gap = length(from_start) - wave.x;
    // Most dust is nowhere near the wave.
    if (wave.y < 0.01 || gap > 0.45 || gap < -0.75) { continue; }
    let lean = lobes(from_start / (gap + wave.x + 1e-3), k);
    for (var s = 0; s < PARTS; s++) {
      let d = p - params.origins[k].xyz;
      let r = length(d) + 1e-3;
      let x = r - wave.x + WAVE_SPEED * part * (f32(PARTS - 1 - s) + 0.5);
      // Pushed out by the front and drawn most of the way back behind it.
      let front = exp(-x * x / 0.011);
      let behind = exp(-(x + 0.26) * (x + 0.26) / 0.030);
      // Always slower than the wave, or dust would ride along on it.
      let speed = 2.6 * tanh((front * 2.2 - behind * 1.2) * wave.y * lean / 2.6);
      let push = d / r * speed * part;
      p += push;
      pushed += push;
      heat += front * wave.z * lean * part * 7.0;
    }
  }
  v += pushed / dt;
  dust.place = vec4f(p, dust.place.w);
  // Blur follows the path seen on screen, not every jitter along it.
  dust.motion = vec4f(mix(dust.motion.xyz, v, 0.6), clamp(heat, 0.0, 2.0));
  particles[i] = dust;

  let cell = vec3i(floor(to_uvw(p) * f32(CELLS)));
  if (all(cell >= vec3i(0)) && all(cell < vec3i(i32(CELLS)))) {
    let n = i32(CELLS);
    atomicAdd(&crowd[cell.x + n * (cell.y + n * cell.z)], 1u);
  }
}
