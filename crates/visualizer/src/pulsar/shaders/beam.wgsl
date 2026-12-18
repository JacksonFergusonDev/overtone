// Downbeats: matter thrown out along the magnetic poles. The flare runs up
// the beam as it swings past the viewer, and a drop adds a second pair.

fn place(seed: vec4f, index: u32) -> Point {
  let m = scene.magnetic.xyz;
  let a = normalize(cross(scene.spin.xyz, m));
  let flare = scene.mood.y;
  let flare_age = scene.mood.z;
  let over = crossed();
  let second = fract(seed.w * 4.0) < 0.4;
  let power = select(1.0, over * 0.8, second);
  var axis = select(m, a, second);
  let right = select(a, m, second);
  let up = cross(axis, right);
  if (seed.w < 0.5) {
    axis = -axis;
  }

  let run = fract(seed.x + rig.time * (0.16 + 0.20 * seed.y));
  let reach = run * run * 1.9;
  var spread = sqrt(fract(seed.y * 71.0));
  spread *= spread;
  let width = 0.008 + reach * (0.070 + flare * 0.045);
  let swirl = seed.z * TAU + log(reach + 0.05) * 5.0 - rig.time * 1.6;
  let fray = (noise3(vec3f(reach * 1.4 - rig.time * 0.35, seed.z * 0.6, 0.2)) - 0.5) * 0.10 * reach;
  let p = axis * (star_radius() * 0.8 + reach)
    + (right * cos(swirl) + up * sin(swirl)) * (width * spread + fray);

  let tone = spectrum(clamp(0.04 + reach * 0.75, 0.0, 0.96));
  let pulse = exp(-sq((reach - flare_age * 2.1) * 6.0) - flare_age * 1.6);
  var level = (0.06 + tone * 0.40) * (0.30 + energy() * 0.30 + flare * 1.5) + pulse * flare * 2.0;
  level *= exp(-reach * 1.5) * smoothstep(0.0, 0.04, run) * (1.0 - smoothstep(0.85, 1.0, run)) * power;
  var tint = mix(cool_tone(), pale_tone(), clamp(0.35 + (1.0 - spread) * 0.4 + pulse * 0.3, 0.0, 1.0));
  if (second) {
    tint = mix(tint, hot_tone(), 0.75);
  }
  return emit(p, tint * level * (0.4 + fract(seed.z * 53.0)), 1.6);
}
