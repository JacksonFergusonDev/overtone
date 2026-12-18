// The drop: the star blows off a shell. A thin front outruns everything, and
// the torn gas behind it hangs in the air for several bars.

fn place(seed: vec4f, index: u32) -> Point {
  let age = scene.drop.x;
  var dir = on_sphere(seed.x, seed.y);
  let id = vec3f(scene.drop.z * 0.137);
  // Pull particles toward the creases of a noise field to make filaments.
  let front = seed.z < 0.22;
  var q = dir * 0.52 + id;
  for (var i = 0; i < select(2, 0, front); i++) {
    let here = noise3(q);
    let slope = vec3f(noise3(q + vec3f(0.02, 0.0, 0.0)), noise3(q + vec3f(0.0, 0.02, 0.0)), noise3(q + vec3f(0.0, 0.0, 0.02))) - here;
    let crease = here - 0.5;
    dir = normalize(dir - slope * sign(crease) * min(abs(crease) * 14.0, 1.6));
    q = dir * 0.52 + id;
  }
  let depth = noise3(dir * 0.9 + id * 1.7);
  let gas = (0.16 + 0.72 * (1.0 - exp(-age * 0.8)) + age * 0.018)
    * (0.45 + depth * 0.95 + (fract(seed.z * 37.0) - 0.5) * (0.05 + 0.35 * seed.w * seed.w));
  let r = select(gas, drop_shell() * (1.0 - 0.10 * seed.w * seed.w * seed.w), front);
  var p = dir * r;
  let turn = age * 0.12;
  let spin_axis = scene.spin.xyz;
  p = p * cos(turn) + cross(spin_axis, p) * sin(turn) + spin_axis * dot(spin_axis, p) * (1.0 - cos(turn));
  p += (vec3f(noise3(p * 0.9 + rig.time * 0.01), noise3(p * 0.9 + 0.4), noise3(p * 0.9 + 0.8 - rig.time * 0.01)) - 0.5) * 0.16 * min(age, 2.0);

  var level = select(
    scene.drop.y * (exp(-age / 3.8) * 0.42 + exp(-age * 3.0) * 0.40),
    drop_shell_fade() * 2.6 * pow(1.0 - abs(dir.z), 2.5),
    front);
  level *= smoothstep(0.0, 0.04, age);
  var tint = mix(hot_tone(), cool_tone(), smoothstep(0.35, 0.75, depth + (seed.w - 0.5) * 0.2));
  tint = mix(tint, pale_tone(), select(exp(-age * 4.0) * 0.25, 0.6, front));
  return emit(p, tint * level * (0.3 + 1.4 * fract(seed.w * 211.0)), 1.6);
}
