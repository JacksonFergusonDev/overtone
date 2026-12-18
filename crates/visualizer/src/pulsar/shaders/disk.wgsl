// Kicks, hats, and the build: a sheet of matter around the star's equator.
// Each kick crosses it as a real wave whose height is that kick's waveform,
// hats light up single grains, and a build drags the whole sheet inward.

fn place(seed: vec4f, index: u32) -> Point {
  let spin_axis = scene.spin.xyz;
  let facing = scene.facing.xyz;
  let side = cross(spin_axis, facing);
  let turns = scene.spin.w;
  let disk_turns = scene.magnetic.w;
  let infall = scene.bass.z;
  let u = fract(seed.x - infall * (0.030 + 0.030 * seed.w));
  let radius = 0.125 * exp(u * 2.45);
  let edge = smoothstep(0.0, 0.05, u) * ease(1.0, 0.75, u);

  let grain = fract(seed.y * 173.0);
  let angle = (seed.y + disk_turns * (0.75 + 0.5 * seed.z)) * TAU - log(radius) * 2.2;
  let belt = vec2f(cos(angle), sin(angle));

  // Gas is clumpy: density follows noise that turns with the sheet.
  var drift = belt * radius;
  let c = cos(disk_turns * TAU);
  let sn = sin(disk_turns * TAU);
  drift = mat2x2f(c, -sn, sn, c) * drift;
  var clump = noise3(vec3f(drift * 1.5, 0.3 + rig.time * 0.008)) * 0.62 + noise3(vec3f(drift * 4.1, 0.7)) * 0.38;
  clump = smoothstep(0.36, 0.72, clump);
  var arms = 0.5 + 0.5 * cos(2.0 * (angle - turns * TAU + log(radius) * 3.4));
  arms *= arms;

  var lift = bell(fract(seed.z * 331.0), fract(seed.w * 127.0)) * 0.010 * (0.4 + radius * 1.6);
  var crest = 0.0;
  var young = 0.0;
  let turned = modulo(angle + 0.5 * TAU, TAU) - 0.5 * TAU;
  let fold = abs(turned) / (0.5 * TAU);
  for (var i = 0u; i < KICKS; i++) {
    let ring = scene.rings[i];
    let d = radius - ring.x;
    if (ring.y < 0.004 || abs(d) > 0.22) {
      continue;
    }
    // Steep in front, with a wake behind.
    let front = exp(-d * d * select(260.0, 900.0, d > 0.0));
    let wave = kick_wave(i, 0.004 + fold * 0.992);
    lift += (front * 0.030 + wave * front * 0.070) * ring.y * smoothstep(0.1, 0.3, radius);
    crest += front * ring.y;
    young = max(young, front * ring.w);
  }
  let blast = exp(-sq((radius - drop_shell()) * 7.0)) * drop_shell_fade();
  lift += blast * 0.28 * bell(seed.w, seed.z);

  let p = radius * (belt.x * facing + belt.y * side) + lift * spin_axis;

  let tone = spectrum(clamp(0.05 + u * 0.8, 0.0, 0.95));
  var level = (0.05 + clump * 0.50 * (0.4 + arms) + tone * tone * 0.45) * (0.35 + drive() * 0.5 + scene.extra.x * 0.35);
  level *= exp(-u * 1.1) * 1.5;
  level += crest * 1.4 + blast * 0.8;
  level += tension() * exp(-u * 4.0) * 0.6;
  let heat = clamp(crest * 1.3 + blast + tension() * exp(-u * 3.0) * 0.8 + exp(-u * 9.0) * 0.35, 0.0, 1.0);
  var tint = mix(mix(cool_tone(), pale_tone(), 0.25 * clump), hot_tone(), heat);
  tint = mix(tint, pale_tone(), clamp(young * young * 0.45 + blast * 0.3, 0.0, 0.6));
  var light = tint * level * edge * (0.3 + 1.4 * grain * grain);

  var spark = 0.0;
  for (var i = 0u; i < HATS; i++) {
    let glint = scene.glints[i];
    if (glint.y > 0.0) {
      spark += step(0.990, hash1(seed.y * 917.0 + glint.x)) * glint.y;
    }
  }
  // Uneven grains, brightest near the star, so they never read as a starfield.
  light += pale_tone() * spark * edge * exp(-u * 1.7) * (2.0 + 22.0 * grain * grain * grain);
  return emit(p, light, 1.7 + spark * 0.8);
}
