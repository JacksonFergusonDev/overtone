// Moves the particles. The fluid carries them; kick waves pass through them;
// and each lives a few seconds before it starts again on the cloud's surface.

@group(0) @binding(1) var velocity: texture_3d<f32>;
@group(0) @binding(2) var smooth_clamp: sampler;
@group(0) @binding(3) var<storage, read_write> particles: array<Particle>;
@group(0) @binding(4) var<storage, read_write> crowd: array<atomic<u32>>;

override CELLS: u32 = 96u;

// Dust for the cloud and galaxy starts on thin sheets, which the fluid then
// stretches and folds. Filling the space evenly would hide the motion.
fn sheet(i: u32, look: u32, seat: u32, folded: bool) -> vec3f {
  let layer = f32(i % 3u);
  let a = seat_number(seat, i, 1u, 0.012);
  let b = seat_number(seat, i, 2u, 0.012);
  let thin = (seat_number(seat, i, 3u, 1.0) - 0.5) * 0.02;
  if (look == 0u) {
    let dir = on_sphere(a, b);
    var folds = 0.04 * dot(sin(dir.yzx * 6.1 + sin(dir.zxy * 4.3 + layer * 9.0)), vec3f(0.6));
    if (folded) { folds = 0.10 * dot(swirls(dir * 3.4, params.time.x * 0.4 + layer * 9.0), vec3f(0.4)); }
    return dir * (0.34 + 0.30 * layer + folds + thin) * params.looks.w;
  }
  // Arms, with some dust between them.
  let axis = params.axis.xyz;
  let sides = beside(axis);
  let r = 0.14 + 1.15 * sqrt(a);
  let wide = 0.35 + 0.9 * step(0.8, seat_number(seat, i, 4u, 0.0));
  let arm = floor(b * 3.0) * TAU / 3.0 + (fract(b * 3.0) - 0.5) * wide;
  let turn = arm - 2.1 * log(r + 0.1) + params.bass.z * 0.4;
  return ((sides[0] * cos(turn) + sides[1] * sin(turn)) * r + axis * (thin * 2.0 + (layer - 1.0) * 0.03)) * params.looks.w;
}

// A particle's spot in any look. The folds are slow to work out, so a
// rough version stands in unless `folded` is set.
fn spot(i: u32, look: u32, seat: u32, p: vec3f, folded: bool) -> vec3f {
  if (is_structured(look)) { return belongs(i, look, seat, p); }
  return sheet(i, look, seat, folded);
}

// The way to the sphere, kept in a seat: 8 bits of height, 8 of turn. Most
// looks swell straight out to it. The galaxy is flat, so its arms unroll from
// the middle up to the poles, or the sphere would only fill at the equator.
fn unroll(i: u32, p: vec3f, old_look: u32) -> u32 {
  let at = unplace(p * params.looks.w);
  var height = at.y / (length(at) + 1e-3);
  if (old_look == 2u) {
    let far = clamp((length(at.xz) - 0.14) / 1.15, 0.0, 1.0);
    height = (1.0 - far * far) * select(-1.0, 1.0, hash1(f32(i % 8089u) * 0.91) > 0.5);
  }
  let turn = fract(atan2(at.z, at.x) / TAU + 1.0);
  return (u32(clamp(height * 0.5 + 0.5, 0.0, 0.999) * 256.0) << 8u) | u32(min(turn, 0.999) * 256.0);
}
fn rolled(i: u32, seat: u32) -> vec3f {
  let height = (f32(seat >> 8u) + hash1(f32(i % 9973u) * 0.37)) / 128.0 - 1.0;
  let turn = (f32(seat & 255u) + hash1(f32(i % 8191u) * 0.59)) / 256.0 * TAU;
  let flat_r = sqrt(max(0.0, 1.0 - height * height));
  return place(vec3f(cos(turn) * flat_r, height, sin(turn) * flat_r));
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

// The pull a look has on particle `i`: to its spot in a structured look, or
// just back from straying in the others. The sphere takes the spot closest to
// `near`.
fn pull(i: u32, look: u32, seat: u32, p: vec3f, near: vec3f, strength: f32) -> vec3f {
  if (!is_structured(look)) { return homing(p, look) * strength; }
  // A drop breaks the grip, and the pieces find their way back. A few
  // particles barely hold on at any time, and trail off as wisps.
  let grip = params.forms.z * select(1.0, 0.05, hash1(f32(i % 8191u) * 0.37 + 1.0) > 0.93);
  return (belongs(i, look, seat, near) - p) * min(9.0 * grip * strength, 0.5 / max(params.time.y, 1e-4));
}

// How much the fluid moves particles that belong to a look.
fn give(look: u32) -> f32 {
  return select(1.0, mix(1.0, 0.4, min(params.forms.z, 1.0)), is_structured(look));
}

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let i = id.x;
  if (i >= u32(params.eye.w)) { return; }
  let dt = max(params.time.y, 1e-4);
  var state = scramble(i ^ (u32(params.time.z) * 26699u));
  let trait_a = hash1(f32(i % 8191u) * 0.37 + 1.0);
  let first = params.time.z < 1.0;
  let old_look = u32(params.change.x);
  let new_look = u32(params.change.y);
  var step = dt;
  var dust = particles[i];
  let had = u32(params.drop.w);
  if (i >= had) {
    // Joins the cloud by splitting any one that is already there, so the
    // light stays where it is. The loose specks land further off, or each pair
    // would look like one big speck. Steps of 87 keep its layer and looseness (see
    // `is_loose`). The other may have moved on this frame already, which
    // does no harm.
    dust = particles[scramble(state + 7u) % (had / 87u) * 87u + i % 87u];
    let apart = random(&state) * select(0.01, 0.3, is_loose(i));
    dust.place += vec4f(on_sphere(random(&state), random(&state)) * apart, 0.0);
  }
  let before = unpack_motion(dust.motion);

  // A change of look sweeps through, and melts each particle as it passes.
  if (old_look == new_look) {
    if (dust.moved > 0.5) { dust.seats = dust.seats >> 16u; }
    dust.moved = 0.0;
  } else if (params.change.z < 0.0) {
    dust.moved = max(0.0, dust.moved - params.change.w * dt);
  } else {
    let p = dust.place.xyz / params.looks.w;
    let wavy = dot(sin(p.yzx * 5.3 + sin(p.zxy * 3.7 + params.time.x)), vec3f(0.035));
    let reached = 0.5 + 0.36 * dot(p, params.sweep.xyz) + wavy;
    if (dust.moved == 0.0 && clamp(reached, 0.0, 1.0) < params.sweep.w) {
      let best = select(scramble(state) >> 16u, unroll(i, p, old_look), new_look == 3u);
      dust.seats = (dust.seats & 0xffffu) | (best << 16u);
      dust.moved = 1e-4;
    }
    if (dust.moved > 0.0) { dust.moved = min(1.0, dust.moved + params.change.w * dt * (1.0 + 0.05 * trait_a)); }
    // Early on, while the new pull is weak, keep looking for a closer spot.
    // Neighbors then travel together in streams instead of crossing at
    // random. A few tries each frame cost far less than all of them at once.
    if (dust.moved > 0.0 && dust.moved < 0.42 && new_look != 3u) {
      var best = dust.seats >> 16u;
      var closest = distance(spot(i, new_look, best, dust.place.xyz, false), dust.place.xyz);
      for (var k = 0u; k < 2u; k++) {
        let seat = scramble(state + k) >> 16u;
        let away = distance(spot(i, new_look, seat, dust.place.xyz, false), dust.place.xyz);
        if (away < closest) { closest = away; best = seat; }
      }
      dust.seats = (dust.seats & 0xffffu) | (best << 16u);
    }
  }
  let moved = smoothstep(0.0, 1.0, dust.moved);
  let melt = melted(dust.moved);
  let arrived = dust.moved >= 0.5;
  let look = select(old_look, new_look, arrived);

  // Nothing fades out on its way from one look to the next.
  if (melt == 0.0) {
    dust.place.w -= dt / (2.2 + 3.8 * trait_a);
    // Strays fade sooner, above all in a build. Just after a drop they may fly.
    let stray = astray(dust.place.xyz / params.looks.w, look);
    let wild = params.drop.y * exp(-params.drop.x / 1.5);
    if (!is_loose(i)) { dust.place.w -= dt * stray * (0.9 + params.mood.y) * (1.0 - 0.8 * wild); }
  }
  if (dust.place.w <= 0.0 || first) {
    let seat = scramble(state) >> 16u;
    dust.seats = select((dust.seats & 0xffff0000u) | seat, (dust.seats & 0xffffu) | (seat << 16u), arrived);
    var start = on_sphere(random(&state), random(&state));
    if (is_loose(i)) {
      start *= mix(0.7, 2.1, sqrt(random(&state)));
    } else {
      // Straight into place. The sphere's lines take a few tries.
      for (var k = 0; k < select(1, 4, look == 3u); k++) { start = spot(i, look, seat, start, true); }
    }
    dust.place = vec4f(start, select(1.0, random(&state), first));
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
  if (!is_loose(i)) {
    let old_seat = dust.seats & 0xffffu;
    let new_seat = dust.seats >> 16u;
    if (melt == 0.0) {
      v = v * give(look) + pull(i, look, select(old_seat, new_seat, arrived), p, p, 1.0);
    } else {
      // Both looks pull at once, and the balance slides from old to new.
      var toward = p;
      if (new_look == 3u) { toward = mix(rolled(i, new_seat), p, smoothstep(0.35, 0.75, dust.moved)); }
      var force = pull(i, old_look, old_seat, p, p, 1.0 - moved)
        + pull(i, new_look, new_seat, p, toward, moved);
      if (!is_structured(new_look)) {
        // Guide it to where the look's dust starts, then let go.
        force += (sheet(i, new_look, new_seat, false) - p) * 4.0 * moved * (1.0 - smoothstep(0.7, 1.0, dust.moved));
      }
      // Falls in on a curve, and no faster than it can be followed by eye.
      force += cross(params.axis.xyz, force) * 0.35 * melt;
      let calm = 1.0 - melt;
      force *= min(1.0, (2.4 + 30.0 * calm * calm * calm) / (length(force) + 1e-4));
      v = v * mix(mix(give(old_look), give(new_look), moved), 0.5, melt) + force;
      // Momentum, so it swings from one pull to the other.
      v = mix(before.xyz, v, 1.0 - exp(-dt * (9.0 + 200.0 * calm * calm * calm)));
    }
  }

  var heat = before.w * exp(-dt * 2.1);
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
  dust.motion = pack_motion(vec4f(mix(before.xyz, v, select(1.0, 0.6, melt == 0.0)), clamp(heat, 0.0, 2.0)));
  particles[i] = dust;

  let cell = vec3i(floor(to_uvw(p) * f32(CELLS)));
  if (all(cell >= vec3i(0)) && all(cell < vec3i(i32(CELLS)))) {
    let n = i32(CELLS);
    atomicAdd(&crowd[cell.x + n * (cell.y + n * cell.z)], 1u);
  }
}
