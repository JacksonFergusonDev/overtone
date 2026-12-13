// Moves the fluid along with itself and the look, then lets the music push it.

@group(0) @binding(1) var velocity: texture_2d<f32>;
@group(0) @binding(2) var smooth_clamp: sampler;
@group(0) @binding(3) var stirred: texture_storage_2d<rgba16float, write>;

fn at(c: vec2i) -> vec2f {
  return textureLoad(velocity, clamp(c, vec2i(0), vec2i(textureDimensions(velocity)) - 1), 0).xy;
}
fn curl(c: vec2i) -> f32 {
  return at(c + vec2i(1, 0)).y - at(c - vec2i(1, 0)).y - at(c + vec2i(0, 1)).x + at(c - vec2i(0, 1)).x;
}

// Swirls with no sources or sinks, so ink never bunches up in them.
fn swirls(p: vec2f, t: f32) -> vec2f {
  return vec2f(
    cos(p.y + t) + 0.7 * sin(p.y * 1.7 - t * 0.8 + p.x * 0.9) ,
    sin(p.x - t * 0.9) - 0.7 * 0.53 * sin(p.y * 1.7 - t * 0.8 + p.x * 0.9) + cos(p.x * 1.31 + t * 0.6) * 0.6);
}

// What the music does to the fluid here, per second.
fn push(p: vec2f) -> vec2f {
  var f = vec2f(0.0);
  // Bass: whirlpools, wide for low notes and tight for high ones.
  for (var i = 0u; i < 5u; i++) {
    let whirl = params.whirls[i];
    let d = p - whirl.xy;
    f += crossed(d) / whirl.w * exp(-dot(d, d) / (whirl.w * whirl.w)) * whirl.z;
  }
  // Claps: a stylus drawn quickly through the paint.
  for (var i = 0u; i < 4u; i++) {
    let cut = params.cuts[i];
    if (cut.y <= 0.0) { continue; }
    let line = params.slashes[i];
    let d = p - line.xy;
    let along = dot(d, line.zw);
    let off = dot(d, crossed(line.zw)) - cut.z * along * (cut.w - along);
    // The tip moves on as the hit ages.
    let tip = cut.x * 6.0;
    let body = smoothstep(-0.02, 0.06, along) * (1.0 - smoothstep(cut.w - 0.08, cut.w, along)) * exp(-pow((along - tip) / 0.22, 2.0));
    let way = normalize(line.zw + crossed(line.zw) * cut.z * (cut.w - 2.0 * along));
    f += way * body * exp(-off * off / 0.0011) * cut.y * 14.0;
  }
  // Downbeats: a puff each way, rolling up into a pair of curls.
  let d = p - params.focus.xy;
  let along = dot(d, params.focus.zw);
  let off = dot(d, crossed(params.focus.zw));
  f += params.focus.zw * sign(along) * exp(-pow((abs(along) - 0.2) / 0.12, 2.0)) * exp(-off * off / 0.006) * params.beat.z * 2.0;
  return f;
}

// The mandala's fluid is pushed the same way in every fold.
fn pushes(p: vec2f, mandala: f32) -> vec2f {
  if (mandala <= 0.0) { return push(p); }
  let wedge = TAU / params.mandala.x;
  let a = atan2(p.y, p.x) - params.mandala.y;
  let turns = round(a / wedge);
  let back = turns * wedge + params.mandala.y;
  var q = turned(p, -back);
  let flip = select(1.0, -1.0, q.y < 0.0);
  q.y *= flip;
  // Pushes meant for anywhere in the picture are moved into the wedge.
  var f = push(q) + push(turned(q, 2.1)) ;
  f = f * vec2f(1.0, smoothstep(0.0, 0.03, q.y) * smoothstep(0.0, 0.03, dot(q, vec2f(sin(wedge * 0.5), -cos(wedge * 0.5))))) ;
  f.y *= flip;
  f = turned(f, back);
  return mix(push(p), f * 0.5, mandala);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2f(textureDimensions(velocity));
  let h = 2.0 * tank().y / size.y;
  let c = vec2i(id.xy);
  let p = (vec2f(id.xy) + 0.5) * h - tank();
  let dt = params.time.y;
  let t = params.time.x;

  let here = at(c) + flow(p);
  let mid = p - here * dt * 0.5;
  let middle = textureSampleLevel(velocity, smooth_clamp, to_uv(mid), 0.0).xy + flow(mid);
  var v = textureSampleLevel(velocity, smooth_clamp, to_uv(p - middle * dt), 0.0).xy;

  // The grid blurs small whirls away; spin them back up.
  let w = curl(c);
  let slope = vec2f(
    abs(curl(c + vec2i(1, 0))) - abs(curl(c - vec2i(1, 0))),
    abs(curl(c + vec2i(0, 1))) - abs(curl(c - vec2i(0, 1))));
  v += vec2f(slope.y, -slope.x) / (length(slope) + 1e-3) * w * dt * 1.2;

  let part = share(p);
  let mandala = weight_of(MANDALA, part);
  let loose = weight_of(DROPS, part) + 0.35 * weight_of(MARBLE, part) + 0.1 * weight_of(CELLS, part) + 0.3 * weight_of(BRUSH, part);
  let churn = 1.0 + 2.5 * params.drop.y * exp(-params.drop.x / 1.2);
  let roil = loose * churn * (swirls(p * 2.3, t * 0.23) * (0.030 + 0.025 * params.mood.x)
    + swirls(p.yx * 5.2 + 2.0, -t * 0.31).yx * (0.004 + 0.008 * params.bass.w));
  v += (roil - v) * (1.0 - exp(-dt * 1.4));
  v += pushes(p, mandala) * dt * (1.0 - 0.7 * params.mood.y) * (1.0 - 0.6 * weight_of(CELLS, part));

  let edge = max(abs(p.x) / tank().x, abs(p.y) / tank().y);
  v *= 1.0 - 0.6 * smoothstep(0.9, 1.0, edge);
  let speed = length(v);
  v *= min(1.0, 4.0 / max(speed, 1e-4));
  textureStore(stirred, c, vec4f(v, 0.0, 0.0));
}
