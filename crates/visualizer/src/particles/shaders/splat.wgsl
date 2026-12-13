// Draws every particle as a single speck of light, added straight into the
// picture. Each frame nudges the speck at random within its blur, so focus
// and motion blur come out of the crowd instead of costing big soft sprites.

@group(0) @binding(1) var<storage, read> particles: array<Particle>;
@group(0) @binding(2) var light: texture_3d<f32>;
@group(0) @binding(3) var smooth_clamp: sampler;
@group(0) @binding(4) var<storage, read_write> picture: array<atomic<u32>>;

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let i = id.x;
  if (i >= u32(params.eye.w)) { return; }
  var state = scramble((i * 3u + 1u) ^ (u32(params.time.z) * 9781u));
  let dust = particles[i];
  let motion = unpack_motion(dust.motion);
  let melt = melted(dust.moved);
  let moved = smoothstep(0.0, 1.0, dust.moved);
  tint[u32(params.change.x)] = 1.0 - moved;
  tint[u32(params.change.y)] += moved;

  // Most of a sixtieth of a second of shutter, however fast we draw.
  let p = dust.place.xyz - motion.xyz * random(&state) / 75.0;
  let from_eye = p - params.eye.xyz;
  let depth = dot(from_eye, params.forward.xyz);
  if (depth < 0.15) { return; }
  let lens = vec2f(params.right.w, params.up.w);
  var at = vec2f(dot(from_eye, params.right.xyz), dot(from_eye, params.up.xyz)) * lens / depth;
  let short = min(params.size.x, params.size.y);
  let blur = abs(1.0 - params.forward.w / depth) * 0.014 * short + 0.42;
  let turn = random(&state) * TAU;
  let reach = sqrt(random(&state)) * blur;
  let pixel = vec2i(floor(vec2f(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5) * params.size.xy + vec2f(cos(turn), sin(turn)) * reach));
  if (any(pixel < vec2i(0)) || any(pixel >= vec2i(params.size.xy))) { return; }

  let lit = textureSampleLevel(light, smooth_clamp, to_uvw(dust.place.xyz), 0.0);
  let layer = f32(i % 3u);
  let own = hash1(f32(i % 16381u) * 0.71);
  let r = length(dust.place.xyz);
  // Neighboring tones, with a few specks from across the wheel. An even mix
  // of all of them would add up to grey.
  let accent = select(0.0, 0.42, hash1(f32(i % 32749u) * 0.53) > 0.9);
  let tone = dye(layer * mix(0.09, 0.2, params.pattern.z) + own * 0.06 + params.flow.w * 0.33 + r * 0.16 + accent);
  var color = tone * (core_light() * lit.x + key_light() * lit.y + vec3f(0.035));
  color += ember(motion.w) * 0.85;
  // Dust between looks glows as if molten.
  color = color * (1.0 + 0.5 * melt) + ember(0.22 * melt);
  let early = (random(&state) - 0.5) * WAVE_SPEED / 60.0;
  for (var k = 0u; k < 6u; k++) {
    let wave = params.waves[k];
    let d = dust.place.xyz - params.origins[k].xyz;
    let x = length(d) - wave.x - early;
    if (wave.z < 0.01 || x > 0.15 || x < -0.25) { continue; }
    let front = exp(-x * x / select(0.009, 0.003, x > 0.0));
    let out = normalize(d);
    // A thin shell shows most at its rim, where we look along it.
    let rim = 1.0 - abs(dot(out, normalize(from_eye)));
    color += (tone * 1.8 + core_light() * 0.4) * front * wave.z * max(lobes(out, k), 0.0) * (0.25 + 3.2 * rim * rim);
  }
  // Thin, bright edges where the fluid stretches the sheets.
  color *= 0.35 + 1.3 * own * own;
  for (var k = 0u; k < 4u; k++) {
    let glint = params.glints[k];
    if (glint.y > 0.0 && hash1(f32(i % 65521u) * 0.013 + glint.x) > 0.9985) {
      color += (vec3f(1.0, 0.95, 0.88) + tone) * glint.y * 60.0 * own;
    }
  }
  let life = dust.place.w;
  color *= (0.25 + 0.95 * life) * smoothstep(0.0, 0.15, life) * smoothstep(1.0, 0.93, life) * mix(0.25, 1.0, lit.z);
  color *= params.time.w;

  let sum = vec3u(min(color, vec3f(4000.0)) * 1024.0 + vec3f(random(&state), random(&state), random(&state)));
  let cell = 3u * (u32(pixel.x) + u32(pixel.y) * u32(params.size.x));
  if (sum.x > 0u) { atomicAdd(&picture[cell], sum.x); }
  if (sum.y > 0u) { atomicAdd(&picture[cell + 1u], sum.y); }
  if (sum.z > 0u) { atomicAdd(&picture[cell + 2u], sum.z); }
}
