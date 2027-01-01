// What flies over the machine: embers that always rise, the sparks each hat
// strikes from a seam, and the burst of a drop.

// How many of the particles are embers, and how many wait for a hat. The rest
// wait for a drop.
const EMBERS = 0.3;
const STRUCK = 0.58;

// A particle at `p`, `size` world units wide, drawn as at least a pixel.
fn show(p: vec3f, size: f32, light: vec3f) -> Point {
  let v = p - scene.eye;
  let far = dot(v, scene.ahead);
  if (far < 0.3) {
    return hidden();
  }
  let side = min(rig.resolution.x, rig.resolution.y);
  let at = vec2f(dot(v, scene.right), dot(v, scene.up)) * scene.lens / far * side / rig.resolution;
  // Out of focus, its light spreads over a wider disc.
  let blur = abs(far - length(scene.eye)) * 0.0045;
  let wide = size + blur;
  let pixels = wide * scene.lens / far * side * 0.5;
  let drawn = max(pixels, 1.5);
  let thinned = pow(size / wide, 1.5) * (pixels / drawn) * (pixels / drawn);
  return Point(at, drawn * 2.0, light * thinned, clamp(blur / max(size, 1e-4) * 0.5, 0.0, 1.0));
}

// A slow draft, the same for neighbors.
fn draft(p: vec3f) -> vec3f {
  let q = p * 0.5;
  return vec3f(noise3(q), noise3(q.yzx + 0.31), noise3(q.zxy + 0.67)) - 0.5;
}

fn ember(seed: vec4f, kind: f32) -> Point {
  // Each lives a whole number of times while the clock goes round once.
  let lives = 8.0 + floor(seed.z * 11.0);
  let age = fract(scene.embers / 64.0 * lives + seed.w * 37.0);
  let turn = kind * TAU + scene.drain * age * 3.0;
  // A build draws them in to the spire.
  let out = sqrt(seed.y) * 0.95 * (1.0 - scene.drain * 0.85 * smoothstep(0.0, 0.6, age));
  var p = vec3f(cos(turn) * out, sin(turn) * out, 0.0);
  let ring = ring_at(out);
  p.z = ring.x + 0.02 + age * (0.35 + 0.5 * seed.z + scene.drain * 0.5);
  p += draft(vec3f(p.xy, p.z + seed.w)) * vec3f(0.5, 0.5, 0.1) * age;
  let alive = ease(0.0, 0.12, age) * ease(1.0, 0.45, age);
  let level = (0.03 + ring.z) * (0.25 + scene.highs * 1.4 + scene.drain * 0.8);
  let tint = mix(scene.light, vec3f(1.0, 0.86, 0.7), 0.35 * (1.0 - age));
  return show(p, 0.0022 + 0.002 * seed.x, tint * level * alive * 1.3);
}

fn struck(seed: vec4f, kind: f32) -> Point {
  let slot = u32(min(floor(kind * f32(HATS)), f32(HATS - 1u)));
  let burst = scene.sparks[slot];
  let life = 0.3 + 0.55 * seed.z;
  // Sparks follow each other out in threads, so that each leaves a streak.
  let thread = floor(seed.x * 72.0);
  let age = burst.z - fract(seed.x * 72.0) * 0.035;
  if (burst.w <= 0.0 || age <= 0.0 || age > life) {
    return hidden();
  }
  // The mirrors show each burst in every quarter.
  let quarter = u32(thread) % 4u;
  let mirror = vec2f(select(-1.0, 1.0, quarter % 2u == 0u), select(-1.0, 1.0, quarter < 2u));
  let a = hash1(thread * 3.7 + burst.x * 91.0);
  let b = hash1(thread * 8.3 + burst.y * 57.0);
  let pace = 0.35 + 0.9 * hash1(thread * 1.9 + burst.x * 13.0);
  let flat = vec2f(cos(a * TAU), sin(a * TAU)) * (0.25 + 0.55 * b) * pace;
  let slowed = (1.0 - exp(-age * 2.2)) / 2.2;
  let at = burst.xy * mirror + flat * slowed;
  let z = ring_at(length(burst.xy)).x + 0.03 + pace * 1.15 * slowed - 1.3 * age * age;
  let alive = ease(1.0, 0.3, age / life) * ease(0.0, 0.04, burst.z);
  let tint = mix(scene.accent, vec3f(1.0), 0.45);
  return show(vec3f(at, max(z, 0.01)), 0.0022, tint * burst.w * alive * 3.0);
}

fn burst_out(seed: vec4f, kind: f32) -> Point {
  let age = scene.drop_age - 0.1 * seed.w;
  let life = 1.2 + 2.6 * seed.z;
  if (scene.drop_strength <= 0.0 || age <= 0.0 || age > life) {
    return hidden();
  }
  let out = sqrt(seed.y) * 0.9;
  let turn = kind * TAU;
  let from_at = vec2f(cos(turn), sin(turn));
  // Most crawl and a few race ahead.
  let pace = 0.4 + 1.8 * seed.x * seed.x * seed.x;
  let slowed = (1.0 - exp(-age * 1.7)) / 1.7;
  var p = vec3f(from_at * (out + 0.35 * pace * slowed), 0.05 + pace * slowed - 0.07 * age * age);
  p += draft(p + seed.w) * 0.6 * min(age, 2.0);
  let alive = ease(0.0, 0.1, age) * ease(1.0, 0.25, age / life);
  let tint = mix(vec3f(1.0, 0.86, 0.7), scene.light, clamp(age / life * 1.5, 0.0, 1.0));
  return show(p, 0.0022, tint * alive * scene.drop_strength * scene.glow * 2.0);
}

fn place(seed: vec4f, index: u32) -> Point {
  // `seed.w` picks what a particle is, and where it falls within its share is
  // random again.
  if (seed.w < EMBERS) {
    return ember(seed, seed.w / EMBERS);
  }
  if (seed.w < EMBERS + STRUCK) {
    return struck(seed, (seed.w - EMBERS) / STRUCK);
  }
  return burst_out(seed, (seed.w - EMBERS - STRUCK) / (1.0 - EMBERS - STRUCK));
}
