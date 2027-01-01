// The relief of blocks, in linear HDR light.
//
// Mirrors fold the plane again and again until every point lands in one brick
// wall, so a plain wall becomes a mandala. Folding never stretches anything:
// a block is the same size and shape wherever its reflection lands, and a ray
// that crosses a mirror carries on without a break, in a new direction. So a
// pixel's ray can go down through the relief one block at a time, and where
// it meets a wall, a top, or the next mirror is worked out exactly.

// Most blocks and mirrors a ray may pass on its way down.
const STEPS = 20;
const FAR = 1e3;
// The height the camera turns about.
const FOCUS = 0.3;

fn hash(p: vec2f) -> f32 {
  var p3 = fract(vec3f(p.xyx) * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.x + p3.y) * p3.z);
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

fn ring_at(r: f32) -> vec4f {
  let x = min(r / scene.reach, 1.0) * f32(RINGS - 1u);
  let i = min(u32(x), RINGS - 2u);
  return mix(scene.rings[i], scene.rings[i + 1u], x - f32(i));
}

fn top_at(r: f32) -> f32 {
  let i = min(u32(r / scene.reach * f32(RINGS - 1u) + 0.5), RINGS - 1u);
  return scene.tops[i / 4u][i % 4u];
}

// The block a point is over.
struct Block {
  id: vec2f,
  // Where its middle is in the real plane, and its ring there.
  middle: vec2f,
  ring: vec4f,
  height: f32,
  // The point measured from the block's middle, half the block's size, and
  // the folding that got there.
  local: vec2f,
  half_size: vec2f,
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

fn block_at(p: vec2f, dir: vec2f) -> Block {
  let f = fold(p, dir);
  let size = scene.cell.xy;
  let row = floor(f.at.y / size.y);
  let shift = scene.cell.z * modulo(row, 2.0);
  let column = floor(f.at.x / size.x + shift);
  let id = vec2f(column, row);
  let local = f.at - vec2f(column + 0.5 - shift, row + 0.5) * size;
  let middle = p - unfold(f, dir, local);
  let ring = ring_at(length(middle));
  let height = max(ring.x + (hash(id + 17.0) - 0.5) * 2.0 * ring.y, 0.012);
  let half_size = (size - scene.cell.w) * 0.5;
  let span = box_hits(local, f.dir, half_size);
  let cell = box_hits(local, f.dir, size * 0.5);
  return Block(id, middle, ring, height, local, half_size, f,
    span.x, span.y, min(cell.y, f.clear));
}

// What a polished block sees: a lamp over the relief, a long soft box that
// slides across the tops as the lamp goes round, and a dim sky.
fn reflected(dir: vec3f, rough: f32) -> f32 {
  let lamp = normalize(vec3f(scene.lamp * 0.75, 1.0));
  let facing = max(dot(dir, lamp), 0.0);
  let across = dot(dir.xy, vec2f(-scene.lamp.y, scene.lamp.x)) + 0.16;
  let box = exp(-across * across / (0.006 + rough * 0.05)) * smoothstep(0.5, 0.95, dir.z);
  return pow(facing, mix(90.0, 14.0, rough)) * 1.3 + box * 0.55 + 0.05 * max(dir.z, 0.0);
}

@fragment
fn blocks(corner: Corner) -> @location(0) vec4f {
  let size = rig.resolution;
  let screen = min(size.x, size.y);
  let pixel = 2.0 / screen * scene.eye.w;
  let target_at = vec2f(corner.at.x - 0.5, 0.5 - corner.at.y) * size * pixel;

  // Nothing is lit this far out.
  if (dot(target_at, target_at) > 1.75 * 1.75) {
    return vec4f(0.0, 0.0, 0.0, 1.0);
  }

  // The camera turns about the middle of the relief, so leaning it shows the
  // blocks' sides and keeps the subject where it is. Down the ray, x and y
  // follow z.
  let slope = (scene.eye.xy - target_at) / (scene.eye.z - FOCUS);
  let speed = max(length(slope), 1e-4);
  let dir = -slope / speed;
  // Down through the empty air first, a stride at a time.
  var z = scene.ceiling;
  for (var i = 0; i < 6; i++) {
    let top = top_at(length(target_at + slope * (z - FOCUS)));
    let next = max(z - scene.stride / speed, top);
    if (next >= z) {
      break;
    }
    z = next;
  }
  var block = block_at(target_at + slope * (z - FOCUS), dir);
  // 0 on the floor, 1 on a top, 2 on a side.
  var hit = 0;
  for (var i = 0; i < STEPS; i++) {
    // Where the ray comes down to the block's top, if it is above it.
    let down = (z - block.height) * speed;
    let enter = max(block.enter, 0.0);
    let end = min(block.leave, block.next);
    if (enter < end) {
      if (down > enter && down < end) {
        z = block.height;
        block.local += block.folded.dir * down;
        hit = 1;
        break;
      }
      if (down <= enter && z * speed > enter) {
        // A mirror can cut a block into halves of slightly different heights.
        // Coming through it just under the top is still the top.
        hit = select(2, 1, block.enter < 0.0 && block.height - z < 0.03);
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
    block = block_at(target_at + slope * (z - FOCUS), dir);
  }
  // Distance to the block's side, negative inside, and the way out to it.
  let q = abs(block.local) - block.half_size;
  let side = max(q.x, q.y);
  let face = select(vec2f(0.0, 1.0), vec2f(1.0, 0.0), q.x > q.y) * side_of(block.local);
  let out = unfold(block.folded, dir, face);

  let p = target_at + slope * (z - FOCUS);
  let r = length(p);
  let ring = ring_at(r);
  let to_eye = normalize(vec3f(slope, 1.0));
  // Everything falls away to black outside the medallion.
  let fade = exp(-pow(r / 1.12, 4.0));
  let hot = mix(scene.light, vec3f(1.0, 0.93, 0.84), 0.45 * exp(-r * r / 0.03));
  let pale = mix(scene.accent, vec3f(1.0), 0.45);
  // Neighbors burn a little brighter or dimmer, so the seams look alive.
  let flicker = 0.65 + 0.7 * hash(block.id + 3.0);
  // A wave's light takes over from the light it passes through: adding the two
  // would mix them into grey.
  let wave = ring.w;
  let under = ring.z * flicker / (1.0 + 2.0 * wave);

  // What reaches an edge comes from the seam beside it, so each side of a
  // block is lit by its own neighborhood, never evenly all round.
  let beside = ring_at(length(p + out * 0.09));
  let facing = 0.25 + 0.75 * smoothstep(-0.3, 1.0, dot(out, -p / max(r, 1e-3)));

  var light = vec3f(0.0);
  if (hit == 1) {
    // The top: dark, polished metal, a touch out of level so that each block
    // catches the lamp at its own moment, with a bevel round it.
    let lean = vec2f(hash(block.id + 41.0), hash(block.id + 73.0)) - 0.5;
    let width = max(0.006, pixel * 1.5);
    let bevel = smoothstep(-width, 0.0, side);
    let normal = normalize(vec3f(lean * 0.16 + out * bevel * 0.9, 1.0));
    let rough = 0.1 + 0.6 * hash(block.id + 97.0);
    let away = reflect(-to_eye, normal);
    let high = 0.25 + 0.75 * smoothstep(0.0, 0.45, block.height);
    light += scene.metal * reflected(away, rough) * 0.2
      * high * (0.3 + 0.7 * scene.glow) * (1.0 - 0.5 * scene.drain);
    // The light underneath catches the bevels, and spills a little way in.
    let spill = exp(side / 0.016);
    light += scene.light * beside.z / (1.0 + 2.0 * beside.w) * flicker * facing * (bevel * 1.1 + spill * 0.16);

    // Mids: some blocks glow from within.
    let lantern = smoothstep(1.0 - scene.mids * 0.5, 1.04 - scene.mids * 0.3, hash(block.id + 131.0));
    let inside = smoothstep(0.0, 0.02, -side);
    light += mix(scene.light, scene.accent, 0.12) * lantern * (0.35 + 0.65 * inside)
      * (0.15 + block.ring.z) * 1.1 * scene.mids;
    // The heart: the middle blocks are lit right through.
    let core = length(block.middle);
    light += hot * under * exp(-core * core / 0.012) * (0.2 + 0.8 * inside) * 0.5;
    // Highs: a fine light along the edges of the outer blocks.
    light += pale * bevel * scene.highs * scene.glow * smoothstep(0.25, 0.7, r) * 0.5
      * step(0.5, hash(block.id + 151.0));

    // Claps run outward along the spokes, block by block.
    let sector = fold_sector(block.middle, dir).at;
    let along = length(sector);
    let turned = atan2(sector.y, sector.x);
    for (var i = 0u; i < SNARES; i++) {
      let clap = scene.claps[i];
      if (clap.y <= 0.0) {
        continue;
      }
      let off = select(turned, scene.turn.z - turned, clap.z > 0.5) * along;
      let x = (along - clap.x) / 0.24;
      light += pale * exp(-off * off / 0.0035 - x * x) * clap.y * (0.07 + spill * 0.3 + bevel) * 1.9;
    }
    // Hats: single blocks glint on the outer rings.
    let outer = smoothstep(0.38, 0.6, length(block.middle));
    for (var i = 0u; i < HATS; i++) {
      let glint = scene.glints[i];
      if (glint.y > 0.0) {
        light += pale * step(0.93, hash(block.id + glint.x)) * outer * glint.y * (0.04 + spill * 0.3 + bevel) * 1.4;
      }
    }
    // The crest of a wave is lit from below, mostly round the edges.
    light += scene.accent * beside.w * (bevel * 1.3 * facing + spill * 0.14);
  } else {
    // A side, or the floor: lit by what burns below, brightest at the bottom.
    let deep = exp(-z / (0.035 + under * 0.06));
    let wall = select(1.0, 0.55 + 0.45 * abs(dot(out, scene.lamp)), hit == 2);
    light += hot * under * (deep * 5.0 + 0.1) * wall;
    light += scene.accent * wave * (0.16 + deep * 2.2) * wall;
    // The lamp just reaches the top of the walls.
    let upper = exp(-(block.height - z) / 0.03);
    light += scene.metal * upper * max(dot(out, scene.lamp), 0.0) * 0.05 * scene.glow;
  }
  return vec4f(max(light * fade, vec3f(0.0)), 1.0);
}
