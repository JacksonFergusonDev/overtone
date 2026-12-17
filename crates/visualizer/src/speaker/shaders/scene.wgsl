// The speaker and the floor, traced for each pixel in linear HDR, with each
// pixel's blur from depth of field in alpha and its distance for the air.
// A port of `speakerFragment` in `speakerShader.ts`: the cabinet is a rounded
// box, and the drivers are surfaces of revolution cut into its front, found
// by marching the ray through the thin layer they fill.

@group(0) @binding(1) var noise: texture_3d<f32>;
@group(0) @binding(2) var smooth_wrap: sampler;
@group(0) @binding(3) var light_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var<storage, read_write> depth_out: array<f32>;

// The cones reach this far out of the front and this far into it.
const RELIEF_TOP: f32 = 0.05;
const RELIEF_BOTTOM: f32 = -0.115;
const RELIEF_STEPS: i32 = 28;

fn noise3(p: vec3f) -> f32 {
  return textureSampleLevel(noise, smooth_wrap, p, 0.0).r;
}

// ---- The drivers ----

// A rounded ring between two radii, as a share of the driver's radius.
fn ring(x: f32, inner: f32, outer: f32, height: f32) -> f32 {
  let t = (x - (inner + outer) * 0.5) / ((outer - inner) * 0.5);
  return height * sqrt(max(0.0, 1.0 - t * t));
}

// Domed bolt heads around a trim ring, at radius `at` (a share of R).
fn bolts(d: vec2f, r: f32, big: f32, count: f32, at: f32) -> f32 {
  let k = TAU / count;
  let a = (atan2(d.y, d.x) + 0.3 + k * 0.5) - floor((atan2(d.y, d.x) + 0.3 + k * 0.5) / k) * k - k * 0.5;
  let p = vec2f(r * cos(a) - at * big, r * sin(a));
  let q = length(p) / (0.026 * big);
  return 0.03 * big * sqrt(max(0.0, 1.0 - q * q));
}

// A cone driver at radius x (a share of its radius R), its moving parts
// pushed out by e meters. Heights are meters above the front of the box.
fn cone_driver(x: f32, big: f32, e: f32) -> f32 {
  // The trim ring, which doesn't move.
  if (x >= 0.86) { return ring(x, 0.86, 1.0, 0.03 * big); }
  let rim = -0.045 * big;
  // The rubber surround, which rolls between the cone and the frame.
  if (x >= 0.70) {
    let t = (x - 0.70) / 0.16;
    let s = 2.0 * t - 1.0;
    return mix(rim + e, -0.012 * big, t) + 0.05 * big * sqrt(max(0.0, 1.0 - s * s));
  }
  let neck = -0.30 * big;
  // The cone, steep at the neck and flaring toward the rim.
  if (x >= 0.26) {
    let t = (x - 0.26) / 0.44;
    return mix(neck, rim, 1.0 - pow(1.0 - t, 1.6)) + e;
  }
  // The dust cap.
  let t = x / 0.26;
  return neck + 0.12 * big * sqrt(max(0.0, 1.0 - t * t)) + e;
}

// A soft-dome tweeter in a shallow waveguide.
fn tweeter(x: f32, big: f32, e: f32) -> f32 {
  if (x >= 0.90) { return ring(x, 0.90, 1.0, 0.035 * big); }
  let floor_h = -0.16 * big;
  if (x >= 0.30) { return floor_h * pow(1.0 - (x - 0.30) / 0.60, 1.8); }
  if (x >= 0.21) {
    let t = (x - 0.21) / 0.09;
    let s = 2.0 * t - 1.0;
    return mix(floor_h + e, floor_h, t) + 0.035 * big * sqrt(max(0.0, 1.0 - s * s));
  }
  let t = x / 0.21;
  return floor_h + 0.13 * big * sqrt(max(0.0, 1.0 - t * t)) + e;
}

fn port_distance(b: vec2f) -> f32 {
  var q = b - PORT;
  q.x = max(abs(q.x) - 0.08, 0.0);
  return length(q) - 0.02;
}

// Height of the speaker's front at b, with the three cones out by e.
fn relief(b: vec2f, e: vec3f) -> f32 {
  var d = b - SUB;
  var r = length(d);
  if (r < SUB_R) {
    let x = r / SUB_R;
    var h = cone_driver(x, SUB_R, e.x);
    if (x >= 0.86) { h += bolts(d, r, SUB_R, 8.0, 0.93); }
    return h;
  }
  d = b - WOOF;
  r = length(d);
  if (r < WOOF_R) {
    let x = r / WOOF_R;
    var h = cone_driver(x, WOOF_R, e.y);
    if (x >= 0.86) { h += bolts(d, r, WOOF_R, 6.0, 0.93); }
    return h;
  }
  d = b - TWEET;
  r = length(d);
  if (r < TWEET_R) {
    let x = r / TWEET_R;
    var h = tweeter(x, TWEET_R, e.z);
    if (x >= 0.90) { h += bolts(d, r, TWEET_R, 4.0, 0.95); }
    return h;
  }
  let port = port_distance(b);
  if (port < 0.0) { return -0.075 * smoothstep(0.0, 0.010, -port); }
  return 0.0;
}

struct Part {
  kind: i32,
  local: vec2f,
  x: f32,
}

// Which part is at b: 0 front, 1 trim, 2 bolt, 3 surround, 4 cone,
// 5 dust cap, 6 dome, 7 waveguide, 8 port. Also where in the driver it is.
fn part_at(b: vec2f) -> Part {
  var local = b - SUB;
  var r = length(local);
  var x = r / SUB_R;
  if (x < 1.0) {
    if (x >= 0.86) { return Part(select(1, 2, bolts(local, r, SUB_R, 8.0, 0.93) > 1e-5), local, x); }
    return Part(select(select(5, 4, x >= 0.26), 3, x >= 0.70), local, x);
  }
  local = b - WOOF;
  r = length(local);
  x = r / WOOF_R;
  if (x < 1.0) {
    if (x >= 0.86) { return Part(select(1, 2, bolts(local, r, WOOF_R, 6.0, 0.93) > 1e-5), local, x); }
    return Part(select(select(5, 4, x >= 0.26), 3, x >= 0.70), local, x);
  }
  local = b - TWEET;
  r = length(local);
  x = r / TWEET_R;
  if (x < 1.0) {
    if (x >= 0.90) { return Part(select(1, 2, bolts(local, r, TWEET_R, 4.0, 0.95) > 1e-5), local, x); }
    return Part(select(select(6, 3, x >= 0.21), 7, x >= 0.30), local, x);
  }
  return Part(select(0, 8, port_distance(b) < 0.0), b, 2.0);
}

// Whether b is far enough from every driver and the port that the front
// there is flat, unshadowed, and can't be hidden behind a raised ring.
fn plain_front(b: vec2f, margin: f32) -> bool {
  return length(b - SUB) > SUB_R + margin
    && length(b - WOOF) > WOOF_R + margin
    && length(b - TWEET) > TWEET_R + margin
    && port_distance(b) > margin;
}

fn driver_at(b: vec2f) -> i32 {
  if (length(b - SUB) < SUB_R) { return 0; }
  if (length(b - WOOF) < WOOF_R) { return 1; }
  if (length(b - TWEET) < TWEET_R) { return 2; }
  return -1;
}

fn above(p: vec3f, e: vec3f) -> bool {
  return p.z - FRONT >= relief(vec2f(p.x, p.y - BASE), e);
}

// Marches a ray that meets the front down through the layer the drivers
// fill, and returns the distance to where it meets their surface.
fn march_relief(o: vec3f, d: vec3f, e: vec3f) -> f32 {
  let t0 = (FRONT + RELIEF_TOP - o.z) / d.z;
  let t1 = (FRONT + RELIEF_BOTTOM - o.z) / d.z;
  // Steps of about 4 mm across the front: few when looking straight at it,
  // more when looking along it.
  let across = length(d.xy / d.z) * (RELIEF_TOP - RELIEF_BOTTOM);
  let steps = i32(clamp(ceil(across / 0.004), 8.0, f32(RELIEF_STEPS)));
  let stride = (t1 - t0) / f32(steps);
  var before = t0;
  var t = t1;
  for (var i = 1; i <= steps; i++) {
    let at = t0 + stride * f32(i);
    if (!above(o + d * at, e)) {
      t = at;
      break;
    }
    before = at;
  }
  for (var i = 0; i < 5; i++) {
    let mid = (before + t) * 0.5;
    if (!above(o + d * mid, e)) { t = mid; } else { before = mid; }
  }
  return t;
}

// How much of the key light reaches p on the front, past the rings and
// surrounds between them.
fn relief_shadow(p: vec3f, l: vec3f, e: vec3f) -> f32 {
  var shade = 1.0;
  var s = 0.002;
  for (var i = 0; i < 8; i++) {
    let q = p + l * s;
    if (q.z > FRONT + RELIEF_TOP) { break; }
    let gap = q.z - FRONT - relief(vec2f(q.x, q.y - BASE), e);
    shade = min(shade, clamp(10.0 * gap / s, 0.0, 1.0));
    if (shade < 0.01) { break; }
    s += 0.004 + s * 0.45;
  }
  return shade;
}

// ---- The cabinet and its plinth ----

fn round_box(p: vec3f, b: vec3f, r: f32) -> f32 {
  let q = abs(p) - b + r;
  return length(max(q, vec3f(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0) - r;
}

fn body(p: vec3f) -> f32 {
  let cabinet = round_box(p - vec3f(0.0, 0.555, 0.0), vec3f(0.18, 0.53, 0.21), 0.012);
  let plinth = round_box(p - vec3f(0.0, 0.0125, 0.0), vec3f(0.205, 0.0125, 0.235), 0.004);
  return min(cabinet, plinth);
}

fn body_normal(p: vec3f) -> vec3f {
  let k = vec2f(1.0, -1.0) * 0.0004;
  return normalize(
    k.xyy * body(p + k.xyy) + k.yyx * body(p + k.yyx)
    + k.yxy * body(p + k.yxy) + k.xxx * body(p + k.xxx));
}

// The distance to the cabinet along the ray, or -1 if it misses.
fn trace_body(o: vec3f, d: vec3f) -> f32 {
  let inv = 1.0 / d;
  let a = (vec3f(-0.21, 0.0, -0.24) - o) * inv;
  let b = (vec3f(0.21, 1.09, 0.24) - o) * inv;
  let near = min(a, b);
  let far = max(a, b);
  let enter = max(max(near.x, near.y), near.z);
  let exit = min(min(far.x, far.y), far.z);
  var t = max(enter, 0.0);
  if (exit < t) { return -1.0; }
  for (var i = 0; i < 40; i++) {
    let h = body(o + d * t);
    if (h < 0.0001 + t * 0.00025) { return t; }
    t += h;
    if (t > exit) { return -1.0; }
  }
  return t;
}

// How much of a light at distance `reach` along l reaches p past the cabinet.
fn body_shadow(p: vec3f, l: vec3f, reach: f32) -> f32 {
  var shade = 1.0;
  var t = 0.01;
  for (var i = 0; i < 16; i++) {
    let h = body(p + l * t);
    shade = min(shade, 9.0 * h / t);
    if (shade < 0.005 || t > reach) { break; }
    t += clamp(h, 0.012, 0.25);
  }
  return clamp(shade, 0.0, 1.0);
}

// ---- Light ----

struct Surface {
  albedo: vec3f,
  rough: f32,
  metal: f32,
  sheen: f32,
}

// Light from a point source of the given color, falling off with distance.
fn light_from(p: vec3f, n: vec3f, v: vec3f, source: vec3f, color: vec3f, s: Surface) -> vec3f {
  var l = source - p;
  let d2 = max(dot(l, l), 1e-3);
  l *= inverseSqrt(d2);
  let nl = dot(n, l);
  if (nl <= 0.0) { return vec3f(0.0); }
  let h = normalize(l + v);
  let nh = max(dot(n, h), 0.0);
  let nv = max(dot(n, v), 1e-3);
  let vh = max(dot(v, h), 0.0);
  let a = s.rough * s.rough;
  let a2 = a * a;
  let dd = nh * nh * (a2 - 1.0) + 1.0;
  let dist = a2 / (PI * dd * dd);
  let k = (s.rough + 1.0) * (s.rough + 1.0) / 8.0;
  let g = nl / (nl * (1.0 - k) + k) * nv / (nv * (1.0 - k) + k);
  let f0 = mix(vec3f(0.04), vec3f(0.55), s.metal);
  let f = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
  let spec = dist * g * f / (4.0 * nv);
  let diffuse = s.albedo * (1.0 - s.metal) / PI * nl;
  // Rubber and fabric catch light at grazing angles.
  let sheen = vec3f(0.05) * s.sheen * pow(1.0 - nv, 3.0) * nl;
  return (diffuse + spec + sheen) * color / d2;
}

fn lit(p: vec3f, n: vec3f, v: vec3f, s: Surface, key_shade: f32, ao: f32) -> vec3f {
  var light = light_from(p, n, v, params.key.xyz, params.key_color.xyz, s) * key_shade;
  light += light_from(p, n, v, params.rim.xyz, params.rim_color.xyz, s);
  // A faint bounce from the room, in the key light's color.
  light += s.albedo * params.key_color.xyz * 0.0015 * (0.6 + 0.4 * n.y) * ao;
  return light;
}

fn front_surface(part: Part) -> Surface {
  let local = part.local;
  let mottle = noise3(vec3f(local * 23.0, 0.37));
  switch part.kind {
    case 1: { return Surface(vec3f(0.03), 0.30, 1.0, 0.0); }
    case 2: { return Surface(vec3f(0.0), 0.20, 1.0, 0.0); }
    case 3: { return Surface(vec3f(0.020), 0.55, 0.0, 1.0); }
    case 4: {
      // Pressed paper: radial fibers and a little mottling.
      let around = atan2(local.y, local.x) / TAU;
      let fiber = noise3(vec3f(around * 6.0, part.x * 2.5, 0.61));
      return Surface(vec3f(0.075, 0.07, 0.065) * (0.7 + 0.35 * fiber + 0.25 * mottle), 0.62, 0.0, 0.2);
    }
    case 5: { return Surface(vec3f(0.025), 0.18, 0.0, 0.0); }
    case 6: { return Surface(vec3f(0.06, 0.058, 0.055), 0.72, 0.0, 1.0); }
    case 7: { return Surface(vec3f(0.015), 0.20, 0.0, 0.0); }
    case 8: { return Surface(vec3f(0.006), 0.7, 0.0, 0.0); }
    default: { return Surface(vec3f(0.014) * (0.8 + 0.4 * mottle), 0.40, 0.0, 0.0); }
  }
}

// Walnut veneer, its grain running up the sides and front to back on top.
fn veneer(p: vec3f, n: vec3f) -> Surface {
  let g = select(vec2f(p.x, p.z), vec2f(p.z, p.y), abs(n.x) > 0.5);
  let warp = noise3(vec3f(g.x * 4.0, g.y * 0.5, 0.13));
  let rings = 0.5 + 0.5 * sin(g.x * 140.0 + warp * 18.0);
  let fleck = noise3(vec3f(g.x * 30.0, g.y * 2.0, 0.71));
  let wood = vec3f(0.10, 0.058, 0.032) * (0.6 + 0.3 * rings + 0.35 * fleck);
  return Surface(wood, 0.30 + 0.1 * fleck, 0.0, 0.0);
}

// Light the key light leaves in the air along the ray, which falls off with
// distance from the light like the light itself.
fn air_glow(o: vec3f, d: vec3f, t: f32, source: vec3f) -> f32 {
  let q = o - source;
  let b = dot(d, q);
  let h = sqrt(max(dot(q, q) - b * b, 1e-4));
  return (atan((t + b) / h) - atan(b / h)) / h;
}

fn tap_travel(driver: u32, share: f32) -> f32 {
  return mix(params.travel[driver].x, params.travel[driver].y, share);
}

// The front: the drivers, each moving with its own band. A cone that moved
// during the frame is drawn at each place it went, weighted by how long it
// stayed there, like a camera's shutter.
fn front(o: vec3f, d: vec3f, v: vec3f, p: vec3f, t_in: f32) -> vec4f {
  let b0 = vec2f(p.x, p.y - BASE);
  let margin = 0.02 + RELIEF_TOP * length(d.xy / d.z);
  if (plain_front(b0, margin)) {
    return vec4f(lit(p, vec3f(0.0, 0.0, 1.0), v, front_surface(Part(0, b0, 2.0)), 1.0, 1.0), t_in);
  }
  let rest = vec3f(
    (params.travel[0].x + params.travel[0].y) * 0.5,
    (params.travel[1].x + params.travel[1].y) * 0.5,
    (params.travel[2].x + params.travel[2].y) * 0.5);
  let driver = driver_at(b0);
  var taps = 1u;
  if (driver >= 0 && params.travel[driver].y - params.travel[driver].x > 0.0004) { taps = TAPS; }
  // March once to the cones at the middle of their travel, then slide that
  // hit to each place they went.
  let t = march_relief(o, d, rest);
  let hit = o + d * t;
  let key_shade = relief_shadow(hit, normalize(params.key.xyz - hit), rest);
  let s = front_surface(part_at(vec2f(hit.x, hit.y - BASE)));
  var light = vec3f(0.0);
  var total = 0.0;
  for (var k = 0u; k < taps; k++) {
    var weight = 1.0;
    var e = rest;
    if (taps > 1u) {
      weight = params.dwell[driver][k];
      let share = (f32(k) + 0.5) / f32(TAPS);
      e = vec3f(tap_travel(0u, share), tap_travel(1u, share), tap_travel(2u, share));
    }
    if (weight < 0.04) { continue; }
    var tk = t;
    for (var i = 0; i < 3; i++) {
      let q = o + d * tk;
      tk -= (q.z - FRONT - relief(vec2f(q.x, q.y - BASE), e)) / d.z;
    }
    let q = o + d * tk;
    let b = vec2f(q.x, q.y - BASE);
    let depth = relief(b, e);
    let dh = 0.0008;
    let normal = normalize(vec3f(
      depth - relief(b + vec2f(dh, 0.0), e),
      depth - relief(b + vec2f(0.0, dh), e),
      dh));
    // Deep inside a driver less of the room's light gets in.
    let ao = mix(0.25, 1.0, smoothstep(-0.06, 0.0, depth));
    light += lit(q, normal, v, s, key_shade, ao) * weight;
    total += weight;
  }
  return vec4f(light / max(total, 1e-3), t);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(params.size.xy);
  if (any(id.xy >= size)) { return; }
  let uv = vec2f(f32(id.x) + 0.5, f32(size.y - id.y) - 0.5) / params.size.xy;
  let at = (uv * 2.0 - 1.0) * vec2f(params.size.x / params.size.y, 1.0);
  let o = params.eye.xyz;
  let d = ray(at);
  let v = -d;

  var light = vec3f(0.0);
  var t = 8.0;
  var depth = 1e4;
  let t_body = trace_body(o, d);
  let t_floor = select(1e9, -o.y / d.y, d.y < -1e-4);

  if (t_body >= 0.0 && t_body < t_floor) {
    t = t_body;
    let p = o + d * t;
    let n = body_normal(p);
    if (n.z > 0.9 && p.y > BASE + 0.005) {
      let seen = front(o, d, v, p, t);
      light = seen.rgb;
      t = seen.w;
    } else {
      // The plinth is dark metal, the back plain, and the rest walnut.
      var s = veneer(p, n);
      if (p.y < BASE + 0.001) {
        s = Surface(vec3f(0.02), 0.35, 1.0, 0.0);
      } else if (n.z < -0.5) {
        s = Surface(vec3f(0.02), 0.5, 0.0, 0.0);
      }
      let l = params.key.xyz - p;
      let shade = body_shadow(p + n * 0.002, normalize(l), length(l));
      light = lit(p, n, v, s, shade, 1.0);
    }
    depth = t;
  } else if (t_floor < 1e8) {
    t = t_floor;
    let p = o + d * t;
    let n = vec3f(0.0, 1.0, 0.0);
    let grain = noise3(vec3f(p.xz * 2.7, 0.21));
    let s = Surface(vec3f(0.022) * (0.75 + 0.5 * grain), 0.40, 0.0, 0.0);
    let l = params.key.xyz - p;
    let shade = body_shadow(p + n * 0.002, normalize(l), length(l));
    let ao = 0.3 + 0.7 * smoothstep(0.0, 0.12, body(p));
    light = lit(p, n, v, s, shade * ao, ao);
    depth = t;
  }

  light += params.key_color.xyz * air_glow(o, d, min(t, 8.0), params.key.xyz) * 0.00025;
  textureStore(light_out, id.xy, vec4f(light, blur_at(t, MAX_BLUR)));
  depth_out[id.x + id.y * size.x] = depth;
}
