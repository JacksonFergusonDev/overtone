// The machine of blocks, in linear HDR light.
//
// Mirrors fold the plane again and again until every point lands in one brick
// wall, so a plain wall becomes a mandala. Folding never stretches anything:
// a block is the same size and shape wherever its reflection lands, and a ray
// that crosses a mirror carries on without a break, in a new direction. So a
// pixel's ray can go down through the blocks one at a time, and where it
// meets a side, a top, or the next mirror is worked out exactly.

// Most blocks and mirrors a ray may pass on its way down, and how often a
// shadow looks toward the lamp.
const STEPS = 26;
const SHADOW_STEPS = 3;
const FAR = 1e3;
// How steeply the lamp's light comes down.
const LAMP_RISE = 1.15;

fn hash(n: f32) -> f32 {
  return fract(fract(n * 0.1031 + 0.37) * (n * 7.13 + 41.7));
}

// A point and a direction folded by the mirrors, whether that made a
// reflection (-1) or not (1), and how far along the direction the next mirror
// is.
struct Folded {
  at: vec2f,
  dir: vec2f,
  flip: f32,
  clear: f32,
}

// How far a point `x` from a line is from crossing it at speed `v`.
fn crossing(x: f32, v: f32) -> f32 {
  return select(FAR, -x / v, x * v < 0.0);
}

// Mirrors one side of a line through the middle onto the other.
fn fold_line(f: Folded, normal: vec2f) -> Folded {
  let x = dot(f.at, normal);
  let v = dot(f.dir, normal);
  let clear = min(f.clear, crossing(x, v));
  if (x <= 0.0) {
    return Folded(f.at, f.dir, f.flip, clear);
  }
  return Folded(f.at - 2.0 * x * normal, f.dir - 2.0 * v * normal, -f.flip, clear);
}

// -1 or 1, never 0, so that nothing on a mirror collapses.
fn side_of(v: vec2f) -> vec2f {
  return select(vec2f(-1.0), vec2f(1.0), v >= vec2f(0.0));
}

// Mirrors the plane onto its first quarter.
fn fold_quarter(f: Folded) -> Folded {
  let s = side_of(f.at);
  let clear = min(crossing(f.at.x, f.dir.x), crossing(f.at.y, f.dir.y));
  return Folded(f.at * s, f.dir * s, f.flip * s.x * s.y, min(f.clear, clear));
}

// The mirrors through the middle, which make the spokes.
fn fold_sector(p: vec2f, dir: vec2f) -> Folded {
  let f = fold_line(fold_quarter(Folded(p, dir, 1.0, FAR)), scene.mirrors.xy);
  return fold_line(f, scene.mirrors.zw);
}

fn fold(p: vec2f, dir: vec2f) -> Folded {
  var f = fold_sector(p, dir);
  let c = scene.turn.x;
  let sn = scene.turn.y;
  for (var i = 0u; i < FOLDS; i++) {
    f = fold_quarter(f);
    let q = f.at - scene.folds[i].xy;
    let v = f.dir;
    f.at = vec2f(c * q.x + sn * q.y, c * q.y - sn * q.x);
    f.dir = vec2f(c * v.x + sn * v.y, c * v.y - sn * v.x);
  }
  return f;
}

// A folded vector, back in the real plane, where `f.dir` was `dir`.
fn unfold(f: Folded, dir: vec2f, v: vec2f) -> vec2f {
  return dir * dot(f.dir, v)
    + vec2f(-dir.y, dir.x) * f.flip * dot(vec2f(-f.dir.y, f.dir.x), v);
}

fn top_at(r: f32) -> f32 {
  let i = min(u32(r / scene.reach * f32(RINGS - 1u) + 0.5), RINGS - 1u);
  return scene.tops[i / 4u][i % 4u];
}

// A block's place in each layer. The wall repeats after `SIDE` blocks either
// way.
fn wall_index(column: f32, row: f32) -> u32 {
  return u32(i32(column) & (SIDE - 1)) + u32(SIDE) * u32(i32(row) & (SIDE - 1));
}

// A block `r` from the middle, blended from the two layers of the wall around
// that distance, so that the two halves of a block that a mirror cuts stay in
// step.
fn part_at(column: f32, row: f32, r: f32) -> Part {
  let i = wall_index(column, row);
  let x = min(r / LAYER, f32(LAYERS - 1u) - 0.001);
  let layer = u32(x);
  let near = wall[i + layer * u32(SIDE * SIDE)];
  let far = wall[i + (layer + 1u) * u32(SIDE * SIDE)];
  let t = x - f32(layer);
  return Part(mix(near.stand, far.stand, t), mix(near.lit, far.lit, t));
}

// The block a point is over.
struct Block {
  // Where its middle is in the real plane, and its ring there.
  middle: vec2f,
  ring: vec4f,
  // The height of its underside and of the middle of its top, and how the
  // top slopes.
  bottom: f32,
  top: f32,
  slope: vec2f,
  lit: vec4f,
  // The point measured from the block's middle, half the block's size, the
  // radius of its corners, and the folding that got there.
  local: vec2f,
  half_size: vec2f,
  corner: f32,
  folded: Folded,
  // How far along the ray the block begins and ends, and where the ray
  // leaves the cell or meets a mirror. It misses when it ends before it
  // begins.
  enter: f32,
  leave: f32,
  next: f32,
}

// Where a line from `at` enters and leaves a box around the origin.
fn box_hits(at: vec2f, dir: vec2f, half_size: vec2f) -> vec2f {
  let safe = select(dir, side_of(dir) * 1e-6, abs(dir) < vec2f(1e-6));
  let middle = -at / safe;
  let reach = half_size / abs(safe);
  let enter = middle - reach;
  let leave = middle + reach;
  return vec2f(max(enter.x, enter.y), min(leave.x, leave.y));
}

// Moves where a line goes through a box's side (`sign` -1 in, 1 out) onto
// the box's round corner, if it went through there. `missed` if it passes
// the corner by.
fn corner_hit(at: vec2f, dir: vec2f, half_size: vec2f, radius: f32, t: f32, sign: f32, missed: f32) -> f32 {
  let m = at + dir * t;
  let straight = half_size - radius;
  if (any(abs(m) <= straight)) {
    return t;
  }
  let from_corner = at - side_of(m) * straight;
  let b = dot(from_corner, dir);
  let inside = radius * radius - dot(from_corner, from_corner) + b * b;
  return select(missed, -b + sign * sqrt(max(inside, 0.0)), inside > 0.0);
}

fn block_at(p: vec2f, dir: vec2f) -> Block {
  let f = fold(p, dir);
  let size = scene.cell.xy;
  let row = floor(f.at.y / size.y);
  let shift = scene.cell.z * modulo(row, 2.0);
  let column = floor(f.at.x / size.x + shift);
  let local = f.at - vec2f(column + 0.5 - shift, row + 0.5) * size;
  let middle = p - unfold(f, dir, local);
  let r = length(middle);
  let part = part_at(column, row, r);
  let ring = ring_at(r);
  let gap = part.stand.y * ring.w;
  let tall = max(ring.x + (part.lit.w - 0.5) * 2.0 * ring.y + part.stand.x * ring.w, 0.012);
  let half_size = (size - scene.cell.w) * 0.5;
  let radius = max(scene.round * min(half_size.x, half_size.y), 0.002);
  var span = box_hits(local, f.dir, half_size);
  if (span.x < span.y) {
    span = vec2f(
      corner_hit(local, f.dir, half_size, radius, span.x, -1.0, FAR),
      corner_hit(local, f.dir, half_size, radius, span.y, 1.0, -FAR));
  }
  let cell = box_hits(local, f.dir, size * 0.5);
  return Block(middle, ring, select(-1.0, gap, gap > 0.004), tall + gap, part.stand.zw * ring.w, part.lit,
    local, half_size, radius, f, span.x, span.y, min(cell.y, f.clear));
}

// Distance to a block's side in the plane, negative inside.
fn side_at(block: Block) -> f32 {
  let q = abs(block.local) - block.half_size + block.corner;
  return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - block.corner;
}

// The way out to the nearest side, in the folded plane.
fn way_out(block: Block) -> vec2f {
  let q = abs(block.local) - block.half_size + block.corner;
  let s = side_of(block.local);
  if (q.x > 0.0 && q.y > 0.0) {
    return normalize(q) * s;
  }
  return select(vec2f(0.0, s.y), vec2f(s.x, 0.0), q.x > q.y);
}

// What polished metal sees: a long soft box that slides across the tops as
// the lamp goes round, a strip light opposite it in the accent color, and a
// dim sky that darkens toward the horizon.
fn reflected(dir: vec3f, rough: f32) -> vec3f {
  let lamp = normalize(vec3f(scene.lamp, LAMP_RISE));
  let facing = max(dot(dir, lamp), 0.0);
  let across = dot(dir.xy, vec2f(-scene.lamp.y, scene.lamp.x));
  let along = dot(dir.xy, scene.lamp);
  let wide = 0.01 + rough * 0.07;
  let box = exp(-pow(along - 0.42, 2.0) / wide) * ease(0.9, 0.3, abs(across));
  let strip = exp(-pow(along + 0.5, 2.0) / (wide * 0.6)) * ease(0.8, 0.2, abs(across));
  let key = vec3f(1.0, 0.95, 0.9) * (box * 1.1 + pow(facing, mix(70.0, 12.0, rough)) * 0.8);
  return key + scene.accent * strip * 0.45 + mix(vec3f(0.5), scene.light, 0.3) * 0.07 * max(dir.z, 0.0);
}

// What stands at a point: the heights of its underside and top, and its
// warm light. The short form of `block_at`, for a point no ray goes
// on from, which takes the block to be as far out as the point.
struct Standing {
  bottom: f32,
  top: f32,
  heat: f32,
}

fn reflect_line(p: vec2f, normal: vec2f) -> vec2f {
  return p - 2.0 * max(dot(p, normal), 0.0) * normal;
}

fn standing_at(p: vec2f) -> Standing {
  var q = reflect_line(reflect_line(abs(p), scene.mirrors.xy), scene.mirrors.zw);
  for (var i = 0u; i < FOLDS; i++) {
    q = abs(q) - scene.folds[i].xy;
    q = vec2f(scene.turn.x * q.x + scene.turn.y * q.y, scene.turn.x * q.y - scene.turn.y * q.x);
  }
  let row = floor(q.y / scene.cell.y);
  let shift = scene.cell.z * modulo(row, 2.0);
  let column = floor(q.x / scene.cell.x + shift);
  let r = length(p);
  // The nearer layer alone is close enough here.
  let layer = min(u32(r / LAYER + 0.5), LAYERS - 1u);
  let part = wall[wall_index(column, row) + layer * u32(SIDE * SIDE)];
  let ring = ring_at(r);
  let gap = part.stand.y * ring.w;
  let tall = ring.x + (part.lit.w - 0.5) * 2.0 * ring.y + part.stand.x * ring.w;
  return Standing(gap, tall + gap, part.lit.x * ring.w);
}

// How much of the lamp reaches `p` at height `z`, from 0 to 1. A few looks
// toward the lamp are enough, each softer than the one before.
fn lamp_reaches(p: vec2f, z: f32) -> f32 {
  var clear = 1.0;
  for (var i = 1; i <= SHADOW_STEPS; i++) {
    let on = f32(i) * 0.055;
    let over = z + on * LAMP_RISE;
    let block = standing_at(p + scene.lamp * on);
    let soft = 0.012 + on * 0.35;
    clear = min(clear, max(
      smoothstep(-soft, soft * 0.3, over - block.top),
      smoothstep(0.0, soft, block.bottom - over)));
  }
  return clear;
}

// The furnace's color at `level`: deep and rich low down, pale where it
// burns hardest.
fn hot(level: f32) -> vec3f {
  let pale = smoothstep(0.5, 3.5, level);
  return mix(scene.light * mix(vec3f(1.0), scene.light, 0.35), vec3f(1.0, 0.9, 0.78), pale * 0.6) * level;
}

// What flows over the floor of the furnace, around 1.
fn molten(p: vec2f) -> f32 {
  let t = scene.embers / 64.0;
  let bend = noise3(vec3f(p * 0.35, t * 2.0)) - 0.5;
  let n = noise3(vec3f(p * 0.8 + bend * 0.5, t * 3.0));
  return 0.35 + 1.5 * smoothstep(0.3, 0.72, n);
}

// The beam standing on the heart, as the light the ray gathers on its way
// past it, up to `far` along the ray.
fn beam_light(ray: vec3f, far: f32) -> f32 {
  let flat = dot(ray.xy, ray.xy);
  // Where the ray passes nearest to the beam's axis.
  let t = clamp(-dot(scene.eye.xy, ray.xy) / max(flat, 1e-4), 0.0, far);
  let p = scene.eye + ray * t;
  let wide = 0.02 + 0.016 * p.z;
  let d = length(p.xy);
  let tall = exp(-max(p.z, 0.0) / max(scene.beam.y * 0.55, 0.05));
  let core = exp(-d * d / (wide * wide));
  let halo = 0.14 * exp(-d / (wide * 4.0));
  return scene.beam.x * (core + halo) * tall / max(sqrt(flat), 0.25);
}

@fragment
fn blocks(corner: Corner) -> @location(0) vec4f {
  let size = rig.resolution;
  let pixel = 2.0 / min(size.x, size.y) / scene.lens * length(scene.eye);
  let ray = normalize(look_through(corner.at));

  // Down the ray, x and y follow z: a point on it is
  // `target_at + slope * (z - focus)`.
  let slope = ray.xy / min(ray.z, -1e-3);
  let target_at = scene.eye.xy + slope * (scene.focus - scene.eye.z);
  let speed = max(length(slope), 1e-4);
  let dir = -slope / speed;

  // Nothing is lit this far out.
  let high = target_at + slope * (scene.ceiling - scene.focus);
  let low = target_at - slope * scene.focus;
  let passes = low + (high - low) * clamp(-dot(low, high - low) / max(dot(high - low, high - low), 1e-6), 0.0, 1.0);
  if (dot(passes, passes) > 1.6 * 1.6) {
    return vec4f(0.0, 0.0, 0.0, 1.0);
  }

  // Down through the empty air first, a stride at a time.
  var z = scene.ceiling;
  for (var i = 0; i < 16; i++) {
    let top = top_at(length(target_at + slope * (z - scene.focus)));
    let next = max(z - scene.stride / speed, top);
    if (next >= z) {
      break;
    }
    z = next;
  }
  var block = block_at(target_at + slope * (z - scene.focus), dir);
  // 0 on the floor, 1 on a top, 2 on a side.
  var hit = 0;
  for (var i = 0; i < STEPS; i++) {
    let enter = max(block.enter, 0.0);
    let end = min(block.leave, block.next);
    if (enter < end) {
      // How far the ray is above the sloping top, and how fast that closes.
      let above = z - block.top - dot(block.slope, block.local);
      let closing = 1.0 / speed + dot(block.slope, block.folded.dir);
      if (above > closing * enter) {
        if (above < closing * end) {
          let down = above / closing;
          z -= down / speed;
          block.local += block.folded.dir * down;
          hit = 1;
          break;
        }
      } else if (z - enter / speed > max(block.bottom, 0.0)) {
        // A mirror can cut a block into halves of slightly different heights.
        // Coming through it just under the top is still the top.
        hit = select(2, 1, block.enter < 0.0 && above > -0.03);
        z -= enter / speed;
        block.local += block.folded.dir * enter;
        break;
      }
    }
    if (z * speed <= block.next) {
      block.local += block.folded.dir * (z * speed);
      z = 0.0;
      break;
    }
    z -= (block.next + 2e-5) / speed;
    block = block_at(target_at + slope * (z - scene.focus), dir);
  }

  let p = target_at + slope * (z - scene.focus);
  let r = length(p);
  let ring = ring_at(r);
  let side = side_at(block);
  let out = unfold(block.folded, dir, way_out(block));
  let random = block.lit.w * 977.0;
  // Everything falls away to black outside the medallion.
  let fade = exp(-pow(r / 1.1, 4.0));
  let pale = mix(scene.accent, vec3f(1.0), 0.3);
  // Neighbors burn a little brighter or dimmer, so the seams look alive.
  let flicker = 0.65 + 0.7 * hash(random + 3.0);
  let under = ring.z * flicker;

  var light = vec3f(0.0);
  if (hit == 1) {
    // The top: dark, polished metal, a touch out of level so that each block
    // catches the lamp at its own moment, with a bevel round it.
    let width = max(0.005, pixel * 1.5);
    let bevel = smoothstep(-width, 0.0, side);
    let inside = -side;
    // A fine groove runs round each top, a set way in.
    let narrow = min(block.half_size.x, block.half_size.y);
    let groove = abs(inside - narrow * 0.42);
    let thin = max(0.0016, pixel * 0.8);
    let line = ease(thin * 1.8, thin * 0.4, groove) * min(1.0, 0.0016 / pixel);
    let lean = vec2f(hash(random + 41.0), hash(random + 73.0)) - 0.5;
    let tipped = unfold(block.folded, dir, -block.slope);
    let normal = normalize(vec3f(lean * 0.2 + tipped + out * bevel * 0.8, 1.0));
    let rough = 0.08 + 0.55 * hash(random + 97.0);
    let shade = lamp_reaches(p, z + 0.002);
    let seen = reflected(reflect(ray, normal), rough);
    let lamp = normalize(vec3f(scene.lamp, LAMP_RISE));
    let worn = 0.8 + 0.4 * noise3(vec3f(block.local * 2.3, block.lit.w));
    let lit_by = (0.25 + 0.75 * scene.glow) * (1.0 - 0.45 * scene.drain);

    // What stands next to this edge shades it, and throws its own light in.
    let beside = standing_at(p + out * (inside + scene.cell.w + 0.004));
    let wall_up = smoothstep(0.0, 0.1, beside.top - z) * step(0.0, z - beside.bottom);
    let closed = 1.0 - 0.75 * wall_up * exp(-inside / 0.02);
    light += scene.metal * seen * (0.25 + 0.75 * shade) * 0.34 * lit_by * closed * worn * (1.0 - 0.8 * line);
    light += scene.metal * max(dot(normal, lamp), 0.0) * shade * 0.02 * lit_by * closed;

    // The furnace catches the bevels, and spills a little way in. It reaches
    // high blocks less.
    let spill = exp(-inside / 0.014);
    let near = 1.0 - 0.6 * smoothstep(0.02, 0.25, z - ring.x);
    light += hot(under) * near * (bevel * 0.5 + spill * 0.1);
    light += hot(beside.heat * 1.6) * spill * (0.25 + wall_up * 0.5);
    light += hot(block.lit.x * ring.w * 1.9) * (bevel * 0.8 + spill * 0.22 + line * 0.5);

    // Mids: the grooves of some blocks are inlaid with light.
    let inlay = block.lit.z * block.ring.w * scene.glow;
    light += mix(scene.light, scene.accent, 0.15) * inlay * (line * 3.2 + exp(-groove / 0.008) * 0.3);
    // The heart: the middle blocks are lit right through.
    let core = length(block.middle);
    light += hot(ring.z * exp(-core * core / 0.01)) * (0.15 + 0.5 * line + 0.35 * bevel);
    // Claps and hats: the accent, along the edges and over the face.
    let flash = block.lit.y * block.ring.w;
    light += pale * flash * (bevel * 1.1 + line * 0.5 + spill * 0.3 + 0.09 * shade);
  } else if (hit == 2) {
    // A side: lit from below, by the lamp from above, and by its own heat.
    let gap = max(block.bottom, 0.0);
    let deep = exp(-z / (0.03 + under * 0.05)) * molten(p);
    let upper = exp(-(block.top - z) / 0.012);
    let normal = vec3f(out, 0.0);
    light += hot(under * (deep * 2.6 + 0.03));
    // A loose block is lit from underneath, all the way along its edge.
    light += hot(ring.z * 1.5 * step(0.001, gap)) * exp(-(z - gap) / 0.03);
    light += hot(block.lit.x * ring.w * 1.5) * (0.12 + 0.88 * exp(-(block.top - z) / 0.05));
    let sheen = reflected(reflect(ray, normal), 0.5);
    light += scene.metal * (sheen * 0.16 + upper * 0.1) * (0.3 + 0.7 * scene.glow) * smoothstep(0.0, 0.1, z);
    light += pale * block.lit.y * ring.w * upper * 0.5;
  } else {
    // The floor of the furnace.
    light += hot(under * 2.4 * molten(p));
  }
  light *= fade;
  let far = (scene.eye.z - z) / -ray.z;
  light += mix(scene.light, vec3f(1.0, 0.93, 0.84), 0.55) * beam_light(ray, far);
  return vec4f(max(light, vec3f(0.0)), 1.0);
}
