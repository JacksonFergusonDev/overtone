// Pulsar's values and helpers, shared by every pass. Needs rig.wgsl first.
// The star sits at the origin of view space (x right, y up, z toward the
// viewer, 1 = the short side of the picture) and the camera looks at it from
// `CAMERA` away. Nothing is simulated: every particle's position follows from
// its seed and these values, so seeks and resizes are free.

const KICKS = 6u;
const SNARES = 3u;
const HATS = 4u;
const SAMPLES = 128u;
const CAMERA = 1.55;

struct Scene {
  // Weights of the three looks, adding up to 1.
  looks: vec4f,
  primary: vec4f,
  secondary: vec4f,
  // Spin axis, and the star's rotation in turns from 0 to 1.
  spin: vec4f,
  // Magnetic axis, and how far the matter around the star has turned.
  magnetic: vec4f,
  // The equator's direction facing the viewer, and the zoom.
  facing: vec4f,
  // The latest kick's age and light, how hard the crust is cracking, and the
  // music's energy.
  pulse: vec4f,
  // The drop's age, strength, and seed, and how fully the low end plays.
  drop: vec4f,
  // Tension, the downbeat flare and its age, and the swell of the bass.
  mood: vec4f,
  // Phase and lobes of the bass strings, infall, and the aperture.
  bass: vec4f,
  // Mids, how much to brighten each particle to make up for the ones the
  // pace leaves out, and the vocal level.
  extra: vec4f,
  // Per kick: ring radius, brightness (0 when spent), ripple, and width.
  rings: array<vec4f, 6>,
  // Per snare: seed, how far its plasma has flown, and brightness.
  shards: array<vec4f, 3>,
  // Per hat: seed and brightness, 0 once it has faded.
  glints: array<vec4f, 4>,
}

@group(1) @binding(0) var<uniform> scene: Scene;
// The spectrum, then each kick's waveform from 0 to 1.
@group(1) @binding(1) var<storage, read> signals: array<f32>;

fn by_look(a: vec3f, b: vec3f, c: vec3f) -> vec3f {
  return a * scene.looks.x + b * scene.looks.y + c * scene.looks.z;
}

// Each look is one cool tone, one hot tone, and near-white for highlights.
fn cool_tone() -> vec3f {
  return mix(by_look(vec3f(0.16, 0.38, 1.0), vec3f(0.50, 0.30, 0.95), vec3f(0.42, 0.62, 0.72)), scene.secondary.xyz, 0.10);
}

fn hot_tone() -> vec3f {
  return mix(by_look(vec3f(1.0, 0.34, 0.09), vec3f(1.0, 0.24, 0.22), vec3f(1.0, 0.12, 0.05)), scene.primary.xyz, 0.06);
}

fn pale_tone() -> vec3f {
  return by_look(vec3f(0.72, 0.86, 1.0), vec3f(1.0, 0.84, 0.80), vec3f(0.92, 0.97, 1.0));
}

fn tension() -> f32 {
  return scene.mood.x;
}

fn swell() -> f32 {
  return scene.mood.w;
}

fn drive() -> f32 {
  return scene.drop.w;
}

fn energy() -> f32 {
  return scene.pulse.w;
}

fn zoom() -> f32 {
  return scene.facing.w;
}

// Singing: the map's vocal level, or the mids in a breakdown without one, as
// the page has it. `extra.z` is the vocal level.
fn voice() -> f32 {
  return max(scene.extra.z * 0.85, scene.extra.x * (1.0 - drive()) * 0.6);
}

// The latest kick's light, swelling in over a few frames.
fn kick_glow() -> f32 {
  return scene.pulse.y * smoothstep(0.0, 0.04, scene.pulse.x) * exp(-scene.pulse.x * 6.0);
}

fn star_radius() -> f32 {
  return 0.074 * (1.0 + kick_glow() * 0.07 + swell() * 0.05 - tension() * 0.26);
}

fn drop_shell() -> f32 {
  return 1.9 * (1.0 - exp(-scene.drop.x * 1.7));
}

fn drop_shell_fade() -> f32 {
  return scene.drop.y * exp(-scene.drop.x * 1.5);
}

// How bright the second pair of beams is after a drop.
fn crossed() -> f32 {
  return scene.drop.y * exp(-scene.drop.x / 5.5) * smoothstep(0.05, 0.4, scene.drop.x) * drive();
}

fn spectrum(band: f32) -> f32 {
  let x = clamp(band * f32(SAMPLES) - 0.5, 0.0, f32(SAMPLES - 1u));
  let i = u32(floor(x));
  return mix(signals[i], signals[min(i + 1u, SAMPLES - 1u)], x - floor(x));
}

// Kick `row`'s waveform at `t` from 0 to 1, from -1 to 1.
fn kick_wave(row: u32, t: f32) -> f32 {
  let x = clamp(t * f32(SAMPLES) - 0.5, 0.0, f32(SAMPLES - 1u));
  let i = u32(floor(x));
  let base = SAMPLES + row * SAMPLES;
  return mix(signals[base + i], signals[base + min(i + 1u, SAMPLES - 1u)], x - floor(x)) * 2.0 - 1.0;
}

// Projects a particle, spreading its light over a wider disc the further it
// is from the plane of focus.
fn emit(p: vec3f, light_in: vec3f, size: f32) -> Point {
  let w = (CAMERA - p.z) / CAMERA;
  if (w < 0.08) {
    return hidden();
  }
  let side = min(rig.resolution.x, rig.resolution.y);
  var light = light_in;
  // Hidden where the star stands between the particle and the camera.
  let star = star_radius();
  let ray = normalize(p - vec3f(0.0, 0.0, CAMERA));
  let nearest = length(cross(vec3f(0.0, 0.0, CAMERA), ray));
  if (p.z < 0.0) {
    light *= smoothstep(star * 0.985, star * 1.015, nearest);
  }

  let unit = side / 1080.0;
  let sharp = size * unit / w;
  let blur = abs(1.0 / w - 1.0) * scene.bass.w * side;
  let wide = min(sqrt(sharp * sharp + blur * blur), 44.0 * unit);
  let drawn = max(wide, 1.35);
  let lit = light * (sharp * sharp) / (drawn * drawn) * scene.extra.y;
  if (max(max(lit.r, lit.g), lit.b) < 0.0004) {
    return hidden();
  }
  let at = p.xy * zoom() / w * 2.0 * side / rig.resolution;
  return Point(at, drawn, lit, smoothstep(4.0, 12.0, drawn));
}

// The direction through the pixel at `at`, from 0 to 1 with y down.
fn view_ray(at: vec2f) -> vec3f {
  let side = min(rig.resolution.x, rig.resolution.y);
  let uv = vec2f(at.x, 1.0 - at.y);
  let across = (uv - 0.5) * rig.resolution / side / zoom();
  return normalize(vec3f(across, -CAMERA));
}

// A square that stays defined for a negative `x`, where pow(x, 2.0) is not.
fn sq(x: f32) -> f32 {
  return x * x;
}
