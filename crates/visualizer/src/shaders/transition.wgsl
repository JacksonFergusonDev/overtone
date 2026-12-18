// The transitions between visualizers. Each one turns the last graded
// picture of the visualizer you left into the live picture of the one you
// chose, as a function of `p.progress` alone, so a transition can be drawn at
// any moment. Needs screen.wgsl first. Both pictures are sRGB textures, so
// they load as linear light.

struct Params {
  resolution: vec2f,
  // 0 to 1 over the transition, steady in time.
  progress: f32,
  seconds: f32,
  // Random numbers from 0 to 1 that make each transition different.
  seed: vec4f,
  // Dust: columns, rows, pixels between particles, count.
  grid: vec4f,
  variant: u32,
  // Seconds since the last picture, so motion is the same at any frame rate.
  step: f32,
  // Beat cut: seconds until the cut.
  cut: f32,
  // Pictures drawn so far.
  frame: u32,
}

struct Part {
  at: vec2f,
  size: f32,
  alpha: f32,
  color: vec4f,
}

@group(0) @binding(0) var leaving: texture_2d<f32>;
@group(0) @binding(1) var arriving: texture_2d<f32>;
@group(0) @binding(2) var before: texture_2d<f32>;
@group(0) @binding(3) var<uniform> p: Params;
@group(0) @binding(4) var linear: sampler;
@group(0) @binding(5) var<storage, read> focus: vec4f;
@group(0) @binding(6) var flow: texture_2d<f32>;
@group(0) @binding(7) var flow_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var<storage, read_write> focus_out: vec4f;

const TAU: f32 = 6.2831853;

// Perceived brightness of linear light, from 0 to 1.
fn bright(c: vec3f) -> f32 {
  return sqrt(dot(c, vec3f(0.2126, 0.7152, 0.0722)));
}

fn hash(q: vec2f) -> f32 {
  var h = fract(vec3f(q.xyx) * 0.1031);
  h += dot(h, h.yzx + 33.33);
  return fract((h.x + h.y) * h.z);
}

fn smooth_noise(q: vec2f) -> f32 {
  let i = floor(q);
  let f = fract(q);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash(i), hash(i + vec2f(1.0, 0.0)), u.x),
    mix(hash(i + vec2f(0.0, 1.0)), hash(i + vec2f(1.0, 1.0)), u.x),
    u.y);
}

fn clouds(q: vec2f) -> f32 {
  return 0.5 * smooth_noise(q) + 0.3 * smooth_noise(q * 2.03 + 17.1) + 0.2 * smooth_noise(q * 4.1 + 3.7);
}

// The old picture. When it was drawn small to save time, the visualizer's own
// upscale makes it soft.
fn old_at(uv: vec2f) -> vec3f {
  return textureSampleLevel(leaving, linear, uv, 0.0).rgb;
}

fn new_at(uv: vec2f) -> vec3f {
  return textureSampleLevel(arriving, linear, uv, 0.0).rgb;
}

// 1 inside an edge, 0 outside, over a pixel and a half. `inside` is the
// distance past the edge in pixels.
fn crisp(inside: f32) -> f32 {
  return clamp(0.5 + inside / 1.5, 0.0, 1.0);
}

// Wipe: a hard edge crosses the picture and the new one is behind it.
@fragment
fn wipe(corner: Corner) -> @location(0) vec4f {
  let uv = corner.at;
  let q = (uv - 0.5) * p.resolution;
  // Constant speed, with only a little ease at each end.
  let t = mix(p.progress, smoothstep(0.0, 1.0, p.progress), 0.3);
  var revealed = 0.0;
  if (p.variant == 0u) {
    // Straight, a little off square.
    let turn = floor(p.seed.y * 4.0) * 1.5707963 + (p.seed.x - 0.5) * 0.3;
    let direction = vec2f(cos(turn), sin(turn));
    let reach = 0.5 * (abs(direction.x) * p.resolution.x + abs(direction.y) * p.resolution.y) + 2.0;
    revealed = crisp(mix(-reach, reach, t) - dot(q, direction));
  } else if (p.variant == 1u) {
    // A hand sweeping clockwise from twelve o'clock.
    let a = atan2(q.x, -q.y);
    let angle = select(a, a + TAU, a < 0.0);
    let hand = mix(-0.12, TAU + 0.12, t);
    revealed = crisp((hand - angle) * max(length(q), 8.0));
  } else {
    // A circle closing on a point, then opening on the new picture.
    let centre = (p.seed.zw - 0.5) * 0.25 * p.resolution;
    let far = 0.5 * length(p.resolution) + length(centre) + 2.0;
    let closing = t < 0.5;
    let radius = select(
      far * smoothstep(0.0, 1.0, 2.0 * t - 1.0),
      far * (1.0 - smoothstep(0.0, 1.0, 2.0 * t)),
      closing);
    let picture = select(new_at(uv), old_at(uv), closing);
    return vec4f(picture * crisp(radius - length(q - centre)), 1.0);
  }
  return vec4f(mix(old_at(uv), new_at(uv), revealed), 1.0);
}

// Match: the new picture grows out of the old one's light. `focus` is where
// the old picture was brightest and how bright, found when the switch began.
@fragment
fn grow(corner: Corner) -> @location(0) vec4f {
  let uv = corner.at;
  let t = p.progress;
  if (p.variant == 0u) {
    let old = old_at(uv);
    let top = max(focus.z, 0.2);
    let lum = bright(old);
    let e = smoothstep(0.0, 1.0, t);
    let soft = 0.1 * top + 0.02;
    let aspect = vec2f(p.resolution.x / p.resolution.y, 1.0);
    let local = (smooth_noise(uv * aspect * 3.0 + p.seed.xy * 40.0) - 0.5) * 0.18 * top;
    // The brightest areas open first, then darker ones, until all have.
    let level = mix(top + 2.0 * soft, -2.0 * soft, e) + local;
    let open = smoothstep(level - soft, level + soft, lum);
    let edge = (lum - level) / (0.8 * soft);
    let rim = exp(-edge * edge) * smoothstep(0.0, 0.05, t) * (1.0 - smoothstep(0.9, 1.0, t));
    let fresh = new_at(0.5 + (uv - 0.5) * mix(0.86, 1.0, e));
    let glow = mix(old, vec3f(1.0, 0.94, 0.82), 0.5) * rim * 0.3;
    return vec4f(mix(old, fresh, open) + glow, 1.0);
  }
  // Into the brightest point of the old picture, and out of the same point
  // inside the new one.
  let zoom = 14.0;
  let aim = focus.xy;
  var colour = vec3f(0.0);
  var white = 0.0;
  if (t < 0.5) {
    let u = smoothstep(0.0, 1.0, 2.0 * t);
    for (var i = 0; i < 6; i++) {
      let s = exp(log(zoom) * u * (1.0 - 0.07 * f32(i) / 5.0));
      colour += textureSampleLevel(leaving, linear, aim + (uv - aim) / s, 0.0).rgb / 6.0;
    }
    colour *= 1.0 + 0.8 * u * u;
    white = 0.5 * u * u * u;
  } else {
    let v = smoothstep(0.0, 1.0, 2.0 * t - 1.0);
    for (var i = 0; i < 6; i++) {
      let s = exp(log(zoom) * (1.0 - v) * (1.0 - 0.07 * f32(i) / 5.0));
      colour += textureSampleLevel(arriving, linear, aim + (uv - aim) / s, 0.0).rgb / 6.0;
    }
    white = 0.5 * (1.0 - v) * (1.0 - v) * (1.0 - v);
  }
  return vec4f(mix(colour, vec3f(1.0, 0.96, 0.9), white), 1.0);
}

// The film burn's uneven edge, which depends on the picture and the seed but
// not on the time, so it is drawn once at a quarter of the size.
@fragment
fn burn_noise(corner: Corner) -> @location(0) vec4f {
  let uv = corner.at;
  let aspect = vec2f(p.resolution.x / p.resolution.y, 1.0);
  let ragged = (clouds(uv * aspect * 3.2 + p.seed.zw * 31.0) - 0.5) * 0.16
    + (smooth_noise(uv * aspect * 14.0 + p.seed.wz * 7.0) - 0.5) * 0.05;
  return vec4f(ragged, 0.0, 0.0, 1.0);
}

// Film burn: from one corner the old picture overexposes, the glare melts
// through it, and the new picture develops out of what is left.
@fragment
fn burn(corner: Corner) -> @location(0) vec4f {
  let uv = corner.at;
  let aspect = vec2f(p.resolution.x / p.resolution.y, 1.0);
  let hot = vec2f(select(0.0, 1.0, p.seed.x > 0.5), select(0.0, 1.0, p.seed.y > 0.5));
  let across = length(aspect);
  // Distance from the hot corner, with an uneven edge like melted film.
  // The uneven edge, baked once into a small picture by `burn_noise`.
  let ragged = textureSampleLevel(flow, linear, uv, 0.0).x;
  let s = length((uv - hot) * aspect) / across + ragged;
  let front = mix(-0.6, 2.0, mix(p.progress, smoothstep(0.0, 1.0, p.progress), 0.5));
  let ahead = s - front;
  let behind = -ahead;

  // Before the front: exposure climbs and warms toward the edge.
  let near = select(0.0, 1.0 - smoothstep(0.0, 0.7, ahead), ahead > 0.0);
  let near3 = near * near * near;
  var before_front = old_at(uv) * (1.0 + 3.5 * near3);
  before_front *= mix(vec3f(1.0), vec3f(1.0, 0.64, 0.32), near * near);
  before_front += vec3f(1.0, 0.55, 0.2) * 0.3 * near3 * near;
  // A scorched line where the film gives way.
  let scorch = (ahead - 0.012) / 0.014;
  before_front *= 1.0 - 0.75 * exp(-scorch * scorch) * step(0.0, ahead);

  // Behind it: white glare that clears, with amber at its edge, and the new
  // picture overexposed at first and developing to normal.
  let fade = smoothstep(0.03, 0.9, behind);
  let amber_at = behind / 0.07;
  let amber = exp(-amber_at * amber_at);
  var after_front = mix(vec3f(1.0, 0.9, 0.74) * 1.1, new_at(uv) * (1.0 + 1.5 * (1.0 - fade)), fade);
  after_front = mix(after_front, vec3f(1.0, 0.5, 0.16) * 1.4, amber * 0.55 * (1.0 - fade));
  var colour = select(before_front, after_front, behind > 0.0);
  // Grain that changes 24 times a second, strongest in the glare.
  let strength = near3 + (1.0 - fade) * step(0.0, behind);
  let grain = hash(corner.place.xy + floor(p.seconds * 24.0) * 17.0) - 0.5;
  colour += grain * 0.07 * strength;
  return vec4f(max(colour, vec3f(0.0)), 1.0);
}

// Beat cut: the old picture until the cut, then the new one under a flash
// that dies away in a few frames, with a little push in.
@fragment
fn cut(corner: Corner) -> @location(0) vec4f {
  let uv = corner.at;
  let after = p.seconds >= p.cut;
  let since = max(p.seconds - p.cut, 0.0);
  let push = 1.0 + 0.02 * exp(-since * 14.0);
  let shown = select(
    old_at(uv),
    textureSampleLevel(arriving, linear, 0.5 + (uv - 0.5) / push, 0.0).rgb,
    after);
  let flash = select(0.0, 0.08 * exp(-since * 14.0), after);
  return vec4f(mix(shown, vec3f(1.0, 0.97, 0.92), flash), 1.0);
}

// Datamosh: the old picture's pixels smear along the new one's motion, a
// block at a time, before the blocks settle into the new picture.
@fragment
fn mosh(corner: Corner) -> @location(0) vec4f {
  let uv = corner.at;
  let t = p.progress;
  let block = 32.0;
  let cell = floor(corner.place.xy / block);
  let middle = (cell + 0.5) * block / p.resolution;
  let motion = textureSampleLevel(flow, linear, middle, 0.0).xy;
  let push = sin(t * 3.14159265);
  let luck = hash(cell * 1.7 + p.seed.xy * 13.0);
  let drag = motion * push * 2.4 * (0.6 + 0.8 * luck);
  var smear = vec3f(0.0);
  for (var i = 0; i < 6; i++) {
    let along = f32(i) / 5.0;
    smear = max(smear, old_at(uv - drag * along) * (1.0 - 0.08 * f32(i)));
  }
  // The colour channels drag a little differently, as corrupted video does.
  smear.r = mix(smear.r, old_at(uv - drag * 1.12).r, push * 0.7);
  smear.b = mix(smear.b, old_at(uv - drag * 0.88).b, push * 0.7);
  let settle = smoothstep(luck * 0.6, luck * 0.6 + 0.25, t * 1.1);
  let fresh = new_at(uv + motion * push * 0.3 * (1.0 - settle));
  return vec4f(mix(smear, fresh, settle), 1.0);
}

// Dust: when each part of the picture lets go, from 0 to 1. It starts on one
// side and travels with the wind, broken up by clouds.
fn let_go(uv: vec2f) -> f32 {
  let aspect = p.resolution.x / p.resolution.y;
  let angle = p.seed.x * TAU;
  let wind = vec2f(cos(angle), sin(angle));
  let reach = 0.5 * (abs(wind.x) * aspect + abs(wind.y));
  let sweep = clamp(dot((uv - 0.5) * vec2f(aspect, 1.0), wind) / reach * 0.5 + 0.5, 0.0, 1.0);
  let broken = clouds(uv * vec2f(aspect, 1.0) * 6.0 + p.seed.zw * 20.0);
  return clamp(sweep * 0.6 + broken * 0.4, 0.0, 1.0);
}

// How far along a part of the picture is in letting go: below 0 it is
// still the old picture, above 1 its dust is gone.
fn life_of(uv: vec2f) -> f32 {
  return (p.progress - let_go(uv) * 0.3) / 0.7;
}

@fragment
fn dust_base(corner: Corner) -> @location(0) vec4f {
  let uv = corner.at;
  let life = life_of(uv);
  let held = 1.0 - smoothstep(0.0, 0.05, life);
  let revealed = smoothstep(0.0, 0.4, life);
  return vec4f(old_at(uv) * held + new_at(uv) * revealed, 1.0);
}

// One particle for each few pixels of the old picture, in its colour, until
// the wind takes it. Placed where it is drawn, from its number alone.
fn place_dust(i: u32) -> Part {
  let cols = u32(p.grid.x);
  let cell = vec2f(f32(i % cols), f32(i / cols));
  let spacing = p.grid.z;
  let jitter = vec2f(hash(cell + 0.31), hash(cell + 7.7)) - 0.5;
  let origin = (cell + 0.5 + jitter * 0.6) * spacing;
  let uv = origin / p.resolution;
  let life = life_of(uv);
  var part = Part(vec2f(2.0, 2.0), 0.0, 0.0, vec4f(0.0));
  if (life > 0.0 && life < 1.0 && all(uv < vec2f(1.0))) {
    let colour = textureLoad(leaving, vec2i(min(origin, p.resolution - 1.0)), 0).rgb;
    let luck = vec2f(hash(cell + 3.3), hash(cell + 11.1));
    let angle = p.seed.x * TAU;
    let wind = vec2f(cos(angle), sin(angle));
    let travel = 1.0 - (1.0 - life) * (1.0 - life);
    let drift = wind * (0.2 + 0.3 * luck.x) + (luck - 0.5) * 0.3 + vec2f(0.0, -0.05);
    let swirl = vec2f(sin(life * 5.0 + luck.y * TAU), cos(life * 4.0 + luck.x * TAU)) * 0.012 * life;
    let at = origin + (drift * travel + swirl) * p.resolution.y;
    part = Part(
      vec2f(at.x / p.resolution.x * 2.0 - 1.0, 1.0 - at.y / p.resolution.y * 2.0),
      spacing * (1.6 - 0.7 * life),
      pow(1.0 - life, 1.5) * smoothstep(0.0, 0.06, life),
      vec4f(colour * 2.2, 0.0));
  }
  return part;
}

struct Speck {
  @builtin(position) place: vec4f,
  @location(0) corner: vec2f,
  @location(1) light: vec3f,
}

@vertex
fn dust_dots(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Speck {
  let part = place_dust(i);
  let corner = vec2f(f32(v & 1u), f32(v >> 1u)) * 2.0 - 1.0;
  if (part.size <= 0.0) {
    return Speck(vec4f(2.0, 2.0, 2.0, 1.0), corner, vec3f(0.0));
  }
  let at = part.at + corner * part.size / p.resolution;
  return Speck(vec4f(at, 0.0, 1.0), corner, part.color.rgb * part.alpha);
}

@fragment
fn dust_glow(speck: Speck) -> @location(0) vec4f {
  let soft = 1.0 - smoothstep(0.25, 1.0, length(speck.corner));
  return vec4f(speck.light * soft, 1.0);
}

// Moves what the new picture shows, block by block: for each 32 by 32 pixels,
// where the picture went since the last frame, by Lucas and Kanade's method,
// and which way it brightens, for pictures that hardly move.
fn light_now(at: vec2i) -> f32 {
  let last = vec2i(textureDimensions(arriving)) - 1;
  let c = textureLoad(arriving, clamp(at, vec2i(0), last), 0).rgb;
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn light_before(at: vec2i) -> f32 {
  let last = vec2i(textureDimensions(before)) - 1;
  let c = textureLoad(before, clamp(at, vec2i(0), last), 0).rgb;
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn light_mean(at: vec2i) -> f32 {
  return 0.5 * (light_now(at) + light_before(at));
}

@compute @workgroup_size(8, 8)
fn estimate(@builtin(global_invocation_id) id: vec3u) {
  let size = textureDimensions(flow_out);
  if (id.x >= size.x || id.y >= size.y) {
    return;
  }
  if (p.frame == 0u) {
    textureStore(flow_out, vec2i(id.xy), vec4f(0.0));
    return;
  }
  let centre = vec2i(id.xy) * 32 + 16;
  var xx = 0.0001;
  var yy = 0.0001;
  var xy = 0.0;
  var xt = 0.0;
  var yt = 0.0;
  var slope = vec2f(0.0);
  for (var j = -2; j <= 2; j++) {
    for (var i = -2; i <= 2; i++) {
      let at = centre + vec2i(i, j) * 6;
      let gx = 0.5 * (light_mean(at + vec2i(3, 0)) - light_mean(at - vec2i(3, 0)));
      let gy = 0.5 * (light_mean(at + vec2i(0, 3)) - light_mean(at - vec2i(0, 3)));
      let gt = light_now(at) - light_before(at);
      xx += gx * gx;
      yy += gy * gy;
      xy += gx * gy;
      xt += gx * gt;
      yt += gy * gt;
      slope += vec2f(gx, gy);
    }
  }
  let det = xx * yy - xy * xy;
  // Pixels the picture moved. Where the picture is flat the answer means
  // nothing, so it is held to a few pixels.
  var moved = vec2f((-yy * xt + xy * yt) / det, (xy * xt - xx * yt) / det);
  moved = moved * min(1.0, 3.0 / max(length(moved), 0.001));
  // Pixels a second, then the share that moves in a sixtieth of one, so that
  // the smear is the same at any frame rate.
  moved = moved / max(p.step, 0.004) / 60.0;
  let toward = slope / max(length(slope), 0.0001);
  let push = moved / p.resolution * 40.0 + toward * 0.012;
  let shown = push * min(1.0, 0.1 / max(length(push), 0.0001));
  textureStore(flow_out, vec2i(id.xy), vec4f(shown, 0.0, 1.0));
}

// The brightest part of the old picture, for Match: the centre of its
// lightest areas and how light they are, from a grid of 64 by 64 samples.
var<workgroup> sums: array<vec4f, 64>;

@compute @workgroup_size(64)
fn survey(@builtin(local_invocation_index) k: u32) {
  let size = vec2f(textureDimensions(leaving));
  var total = vec3f(0.0);
  var best = 0.0;
  for (var j = 0u; j < 64u; j++) {
    let uv = vec2f(f32(j) + 0.5, f32(k) + 0.5) / 64.0;
    let l = bright(textureLoad(leaving, vec2i(uv * size), 0).rgb);
    let w = pow(l, 8.0);
    total += vec3f(uv * w, w);
    best = max(best, l);
  }
  sums[k] = vec4f(total, best);
  workgroupBarrier();
  for (var stride = 32u; stride > 0u; stride = stride >> 1u) {
    if (k < stride) {
      let other = sums[k + stride];
      sums[k] = vec4f(sums[k].xyz + other.xyz, max(sums[k].w, other.w));
    }
    workgroupBarrier();
  }
  if (k == 0u) {
    let sum = sums[0];
    focus_out = vec4f(select(vec2f(0.5), sum.xy / sum.z, sum.z > 1e-6), sum.w, 0.0);
  }
}
