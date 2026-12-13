// Finds the lines in the ink and lights them as wet paint.

@group(0) @binding(1) var ink: texture_2d<f32>;
// Running totals over the score, newest first, one row per voice: color and,
// in the fourth number, height in even rows and glow in odd ones.
@group(0) @binding(2) var<storage, read> score: array<vec4f>;
@group(0) @binding(3) var picture: texture_storage_2d<rgba16float, write>;

const ENTRIES: f32 = 2047.0;
const ROW: u32 = 2048u;
const RATE: f32 = 60.0;

fn total(row: u32, at: f32) -> vec4f {
  let x = clamp(at, 0.0, ENTRIES - 1.0);
  let i = u32(x);
  let k = row * ROW + i;
  return mix(score[k], score[k + 1u], x - f32(i));
}
// The average of the score over `wide` entries around `at`. Its edges stay
// sharp up close and blend exactly once they are finer than a pixel.
fn average(row: u32, at: f32, wide: f32) -> vec4f {
  let lo = clamp(at - wide * 0.5, 0.0, ENTRIES - 1.0);
  let hi = clamp(at + wide * 0.5, 0.0, ENTRIES - 1.0);
  return (total(row, hi) - total(row, lo)) / max(hi - lo, 1e-4);
}

struct Sample { value: vec3f, dx: vec3f, dy: vec3f }
fn read_ink(at: vec2f) -> Sample {
  let size = vec2i(textureDimensions(ink));
  let f = fract(at);
  let base = vec2i(floor(at));
  let f2 = f * f;
  let f3 = f2 * f;
  // A B-spline: a touch softer than the ink itself, with no kinks to catch light.
  var x = array<f32, 4>((1.0 - 3.0 * f.x + 3.0 * f2.x - f3.x) / 6.0, (4.0 - 6.0 * f2.x + 3.0 * f3.x) / 6.0, (1.0 + 3.0 * f.x + 3.0 * f2.x - 3.0 * f3.x) / 6.0, f3.x / 6.0);
  var y = array<f32, 4>((1.0 - 3.0 * f.y + 3.0 * f2.y - f3.y) / 6.0, (4.0 - 6.0 * f2.y + 3.0 * f3.y) / 6.0, (1.0 + 3.0 * f.y + 3.0 * f2.y - 3.0 * f3.y) / 6.0, f3.y / 6.0);
  var u = array<f32, 4>((-1.0 + 2.0 * f.x - f2.x) * 0.5, (-4.0 * f.x + 3.0 * f2.x) * 0.5, (1.0 + 2.0 * f.x - 3.0 * f2.x) * 0.5, f2.x * 0.5);
  var v = array<f32, 4>((-1.0 + 2.0 * f.y - f2.y) * 0.5, (-4.0 * f.y + 3.0 * f2.y) * 0.5, (1.0 + 2.0 * f.y - 3.0 * f2.y) * 0.5, f2.y * 0.5);
  var out = Sample(vec3f(0.0), vec3f(0.0), vec3f(0.0));
  for (var j = 0; j < 4; j++) {
    for (var i = 0; i < 4; i++) {
      let t = unpack_ink(textureLoad(ink, clamp(base + vec2i(i, j) - 1, vec2i(0), size - 1), 0));
      out.value += t * x[i] * y[j];
      out.dx += t * u[i] * y[j];
      out.dy += t * x[i] * v[j];
    }
  }
  return out;
}

// The room the wet paint reflects: a large window up left, a cool strip low
// on the right, and darkness in between.
fn room(dir: vec3f, rough: f32) -> vec3f {
  let window = vec2f(dot(dir.xy, vec2f(-0.80, -0.60)) - 0.62, dot(dir.xy, vec2f(0.60, -0.80)));
  let w = smoothstep(0.20 + rough, 0.09, abs(window.x)) * smoothstep(0.55 + rough, 0.34, abs(window.y));
  let strip = vec2f(dot(dir.xy, vec2f(0.85, 0.52)) - 0.74, dot(dir.xy, vec2f(-0.52, 0.85)));
  let s = smoothstep(0.10 + rough, 0.03, abs(strip.x)) * smoothstep(0.9, 0.5, abs(strip.y));
  return (vec3f(1.0, 0.95, 0.88) * w * 9.0 + vec3f(0.45, 0.68, 1.0) * s * 4.0) / (1.0 + rough * 4.0) + vec3f(0.02, 0.025, 0.035);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = params.size.xy;
  if (any(vec2f(id.xy) >= size)) { return; }
  let short = min(size.x, size.y);
  let p = (vec2f(id.xy) + 0.5 - size * 0.5) * 2.0 / short;
  let inks = vec2f(textureDimensions(ink));
  let s = read_ink(to_uv(p) * inks - 0.5);
  // Ink cells per unit, then per pixel.
  let per_unit = inks.y / (2.0 * tank().y);
  let pixel = 2.0 / short;

  let slope = vec2f(s.dx.x, s.dy.x) * per_unit * RATE;   // entries per unit
  let at = s.value.x * RATE - params.time.w;
  let steep = length(slope);
  let wide = clamp(steep * pixel * 1.1, 0.02, 90.0);

  let voice = clamp(s.value.y, 0.0, 3.0);
  let row = min(u32(voice), 2u);
  let blend = smoothstep(0.0, 1.0, voice - f32(row));
  let one = average(row, at, wide);
  let two = average(row + 1u, at, wide);
  var color = mix(one.rgb, two.rgb, blend);
  let even = (row & 1u) == 0u;
  let glow = select(one.w, two.w, even);

  // Lines far too fine to see would average out to grey, so they settle into
  // one deep pigment.
  let wash = params.washes[row].rgb * (1.0 - blend) + params.washes[row + 1u].rgb * blend;
  let fine = smoothstep(5.0, 30.0, steep * pixel);
  let grey = dot(color, vec3f(0.2126, 0.7152, 0.0722));
  color = mix(max(mix(vec3f(grey), color, 1.0 + 0.5 * fine), vec3f(0.0)), wash, 0.8 * fine);

  // Height, and which way it slopes.
  let body = max(wide * 1.5, 3.0);
  // Smoothed over a few entries and pixels, so that highlights don't bead.
  let tall = select(row + 1u, row, even);
  let before = total(tall, at - body).w;
  let here = total(tall, at).w;
  let after = total(tall, at + body).w;
  let height = (after - before) / (2.0 * body);
  let rise = ((after - here) - (here - before)) / (body * body);

  // Where the ink ends. Its edge is rounded, like a drop's.
  let edge_slope = vec2f(s.dx.z, s.dy.z) * per_unit;
  let fade = max(length(edge_slope) * pixel, 0.004);
  let cover = smoothstep(0.5 - fade, 0.5 + fade, s.value.z);
  let bank = 1.0 - smoothstep(0.5, 1.0, s.value.z);

  var tilt = slope * rise * 0.022 * (1.0 + params.bass.x) + edge_slope * bank * 0.16;
  // Bass ripples across the wet surface, wide for low notes.
  let q = p * mix(9.0, 24.0, params.bass.y);
  let phase = params.bass.z;
  tilt += params.bass.x * 0.05 * vec2f(
    cos(q.x * 0.9 + q.y * 0.4 + phase) + cos(q.x * 0.5 - q.y * 0.8 - phase * 1.3),
    cos(q.y * 0.9 - q.x * 0.3 - phase * 0.9) + cos(q.y * 0.6 + q.x * 0.7 + phase * 1.1));
  tilt /= 1.0 + 0.55 * length(tilt);
  let n = normalize(vec3f(-tilt, 1.0));
  // Finer lines than pixels would glitter, so they turn matte instead.
  let rough = clamp(wide * 0.10, 0.0, 1.0) + 0.05;

  // One lamp close above the paint, up and to the left of the middle: the ink
  // runs on past its light into the dark.
  let lamp = vec3f(-0.34, -0.42, 0.95) - vec3f(p, 0.0);
  let key = normalize(lamp);
  let reach = 1.9 / (0.55 + dot(lamp, lamp));
  let lit = max(dot(n, key), 0.0);
  let mirror = vec3f(2.0 * n.z * n.xy, 2.0 * n.z * n.z - 1.0);
  let fresnel = 0.038 + 0.95 * pow(1.0 - n.z, 4.0);
  // Thin ink lets less light back out, so it looks deeper.
  let thick = 0.55 + 0.6 * height;
  var light = color * (0.10 + 1.30 * lit) * thick;
  light += color * color * 0.25 * pow(1.0 - n.z, 1.5);
  light += room(mirror, rough) * fresnel * (1.0 + min(glow, 1.0));
  light *= reach * reach;
  light += color * glow * 2.2;

  // Late in a build only the raised lines still catch light,
  // and the ink winding up in the middle glows.
  let core = exp(-dot(p - params.focus.xy, p - params.focus.xy) * 7.0);
  light *= 1.0 - 0.75 * params.mood.z * (1.0 - smoothstep(0.35, 1.2, height)) * (1.0 - core);
  light += color * core * params.mood.z * params.mood.z * (1.2 + 2.0 * height);

  // Bare ground: dark water with the ink's shadow in it.
  let ground = vec3f(0.004, 0.005, 0.010);
  textureStore(picture, id.xy, vec4f(max(mix(ground, light, cover), vec3f(0.0)), 1.0));
}
