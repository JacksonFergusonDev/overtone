// Snares and claps: the crust splits and throws plasma out of a few vents.
// Each vent's spray is drawn out into filaments by the spread of speeds.

fn place(seed: vec4f, index: u32) -> Point {
  let slot = u32(min(floor(seed.w * f32(SNARES)), f32(SNARES - 1u)));
  let shard = scene.shards[slot];
  if (shard.z < 0.002) {
    return hidden();
  }
  let jet = floor(seed.x * 420.0);
  let vent = floor(jet / 70.0);
  let vented = on_sphere(hash1(vent * 3.1 + shard.x), hash1(vent * 7.7 + shard.x * 1.3));
  let thrown = on_sphere(hash1(jet * 5.3 + shard.x), hash1(jet * 2.9 + shard.x));
  let dir = normalize(vented + thrown * (0.20 + 0.45 * hash1(jet * 4.1)) + on_sphere(seed.y, fract(seed.x * 420.0)) * 0.030);
  let pace = hash1(jet * 1.7 + shard.x);
  let speed = 0.16 + 1.0 * pace * pace;
  let lag = pow(seed.z, 1.6);
  let flown = shard.y * speed * (1.0 - lag * 0.75);
  // Plasma is dragged round with the field as it climbs.
  var p = dir * (star_radius() + flown * 1.25);
  p += cross(scene.magnetic.xyz, p) * flown * 2.2;
  p += (vec3f(noise3(p * 1.7), noise3(p * 1.7 + 0.37), noise3(p * 1.7 + 0.71)) - 0.5) * flown * 0.9;

  let level = shard.z * (1.0 - lag * 0.8) * mix(1.8, 6.5, smoothstep(0.0, 0.25, flown));
  let tint = mix(pale_tone(), hot_tone(), clamp(shard.y * 0.9 + lag * 0.3, 0.1, 0.85));
  return emit(p, tint * level * (0.4 + 1.2 * seed.y * seed.y), 1.4);
}
