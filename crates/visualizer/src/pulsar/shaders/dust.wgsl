// Fine dust out to the edges of the view, for depth. Singing lights it up.

fn place(seed: vec4f, index: u32) -> Point {
  var p = vec3f((seed.x - 0.5) * 3.4, (seed.y - 0.5) * 2.4, mix(-1.5, 1.15, seed.z));
  let warp = vec3f(noise3(p * 0.45 + rig.time * 0.006), noise3(p * 0.45 + 0.33), noise3(p * 0.45 + 0.66 - rig.time * 0.005)) - 0.5;
  p += warp * 0.75;
  let singing = voice();
  let r = length(p);
  let curtain = exp(-sq((r - 0.62 - warp.x * 0.5) * 4.5));
  var level = 0.07 + singing * (0.15 + curtain * 2.2);
  level *= 0.25 + 0.9 * pow(seed.w, 14.0);
  let tint = mix(cool_tone(), pale_tone(), 0.35 + 0.45 * seed.w * singing);
  return emit(p, tint * level, 1.9);
}
