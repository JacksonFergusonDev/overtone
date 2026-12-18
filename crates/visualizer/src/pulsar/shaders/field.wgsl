// Bass: particles streaming along the star's magnetic field. Each rides a
// dipole line, r = L sin^2(angle from the magnetic axis), and every line
// vibrates like a string at the pitch of the bass.

fn place(seed: vec4f, index: u32) -> Point {
  let m = scene.magnetic.xyz;
  let a = normalize(cross(scene.spin.xyz, m));
  let b = cross(m, a);
  let star = star_radius();
  let swell_now = swell();
  let bass_lobes = scene.bass.y;
  let bass_phase = scene.bass.x;

  let meridians = 14.0;
  let meridian = floor(seed.x * meridians);
  let shell = floor(seed.z * seed.z * 5.0);
  let strand = meridian + shell * 31.0;
  let stray = bell(fract(seed.x * meridians), seed.w);
  // Most particles hug a line; the rest fill the space between as haze.
  let loose = select(0.010, 0.16, fract(seed.w * 57.0) < 0.22);

  var l = (0.20 + shell * 0.105 + hash1(strand) * 0.06) * (1.0 + swell_now * 0.40 - tension() * 0.36);
  l *= 1.0 + stray * loose * 0.6;
  let run = fract(seed.y + rig.time * (0.020 + 0.018 * hash1(strand + 3.0)));
  let foot = asin(sqrt(min(0.98, star / l)));
  let polar = mix(foot, 0.5 * TAU - foot, run);
  let s = sin(polar);
  var r = l * s * s;

  var longitude = (meridian + 0.5 * modulo(shell, 2.0)) / meridians * TAU
    + stray * loose + 2.1 * scene.looks.z * r;
  // The pluck: a standing wave between the two feet of the line.
  let pluck = sin(polar * bass_lobes + strand) * sin(bass_phase + strand * 1.9) * swell_now * s;
  longitude += pluck * 0.11;
  r *= 1.0 + pluck * 0.07;
  let p = r * (s * (cos(longitude) * a + sin(longitude) * b) + cos(polar) * m);

  // Each kick sends a charge from the poles out to the equator.
  let kick_age = scene.pulse.x;
  let travel = (abs(polar - 0.25 * TAU) - (1.45 - kick_age * 5.0)) * 5.0;
  let charge = scene.pulse.y * smoothstep(0.0, 0.05, kick_age) * exp(-kick_age * 4.5 - travel * travel);
  let level = (0.035 + swell_now * 0.34) * (1.0 - shell * 0.13) * smoothstep(star * 0.9, star * 2.6, r) + charge * 0.6;
  let tint = mix(cool_tone(), pale_tone(), clamp(swell_now * 0.30 + charge * 0.7 + pluck * pluck * 2.0, 0.0, 0.9));
  return emit(p, tint * level * (0.35 + 1.3 * fract(seed.w * 91.0)) * select(1.0, 0.45, loose > 0.1), 1.85);
}
