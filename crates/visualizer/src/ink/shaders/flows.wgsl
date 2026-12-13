// Where each look carries its ink. These are exact formulas rather than
// pushes on the simulated fluid, which would blur them: they give each look
// its structure, and the fluid bends it.

// --- Drops: ink wells up at a few spots and pushes what is there outward.
fn drops_flow(p: vec2f) -> vec2f {
  var u = vec2f(0.0);
  for (var i = 0u; i < 8u; i++) {
    let well = params.wells[i];
    let d = p - well.xy;
    let r2 = dot(d, d);
    // It blooms in uneven petals, which even out where drops meet.
    let a = atan2(d.y, d.x);
    let k = f32(i);
    let petals = floor(5.0 + 4.0 * fract(k * 0.618));
    let turn = params.time.x * 0.05 * (fract(k * 0.5) * 4.0 - 1.0) + k;
    let bloom = sin(a * petals + turn * 3.0) + 0.6 * sin(a * (petals * 2.0 + 1.0) - turn * 5.0);
    u += d * well.z / (r2 + 0.0016) * (1.0 + 0.34 * bloom * smoothstep(0.0, 0.01, r2) * exp(-r2 * 9.0));
  }
  return u;
}

// --- Marble: paint flows both ways from a spine, through two rows of combs.
struct Rows { across: f32, along: f32, side: f32 }
fn rows(p: vec2f) -> Rows {
  let dir = params.marble.xy;
  let across = dot(p, crossed(dir));
  let along = dot(p, dir) + 0.10 * sin(across * 1.7 + params.time.x * 0.11) + 0.05 * sin(across * 4.1 - params.time.x * 0.07);
  return Rows(across, abs(along), select(-1.0, 1.0, along > 0.0));
}
// A row of teeth: how fast it drags the paint along, and how far sideways the
// paint must give way for that. Teeth leave points, not waves.
fn teeth(x: f32) -> vec2f {
  let c = 0.13;
  let mean = 2.0 * c * (1.0 - exp(-0.5 / c));
  let q = fract(x) - 0.5;
  let fall = exp(-abs(q) / c);
  return vec2f(fall - mean, sign(q) * c * (1.0 - fall) - mean * q);
}
fn marble_flow(p: vec2f) -> vec2f {
  let dir = params.marble.xy;
  let speed = params.marble.z;
  let gap = params.marble.w;
  let row = rows(p);
  let m = row.along;
  // Both rows as (zone, slope of the zone).
  let a = teeth(row.across / gap + params.comb.z);
  let b = teeth(row.across / (gap * 2.0) + params.comb.w);
  let first = smoothstep(0.06, 0.2, m) * (1.0 - smoothstep(0.34, 0.5, m));
  let second = smoothstep(0.5, 0.62, m) * (1.0 - smoothstep(0.85, 1.05, m));
  let e = 0.01;
  let first_slope = (smoothstep(0.06, 0.2, m + e) * (1.0 - smoothstep(0.34, 0.5, m + e)) - first) / e;
  let second_slope = (smoothstep(0.5, 0.62, m + e) * (1.0 - smoothstep(0.85, 1.05, m + e)) - second) / e;
  let along = speed * smoothstep(0.0, 0.025, m)
    + speed * (params.comb.x * a.x * first - params.comb.y * b.x * second);
  let across = -speed * (params.comb.x * gap * a.y * first_slope - params.comb.y * gap * 2.0 * b.y * second_slope);
  return dir * along * row.side + crossed(dir) * across;
}

// --- Cells: paint rises in the middle of each cell and sinks at its walls.
struct Cell {
  middle: vec2f,  // from the cell's middle to here
  wall: f32,      // distance to the nearest wall, rounded at the corners
  id: vec2f,      // random numbers of its own
}
fn cell_at(p: vec2f) -> Cell {
  let gap = params.foam.x;
  let t = params.time.x;
  let q = p / gap + vec2f(params.foam.w, 17.3);
  let home = floor(q);
  var spots: array<vec3f, 9>;
  var best = 0u;
  var id = vec2f(0.0);
  for (var i = 0u; i < 9u; i++) {
    let tile = home + vec2f(f32(i % 3u), f32(i / 3u)) - 1.0;
    let own = hash2(tile + params.foam.y * 7.7);
    let shift = 0.5 * (fract(tile.y * 0.5) * 2.0 - 0.5);
    let spot = tile + 0.5 + vec2f(shift * 0.5, 0.0)
      + 0.30 * (own - 0.5) * 2.0 + 0.10 * sin(t * (0.13 + 0.2 * own.yx) + own * TAU);
    let d = q - spot;
    // A larger cell pushes its walls toward its neighbors.
    spots[i] = vec3f(d, dot(d, d) - 0.22 * own.x * own.x);
    if (i == 0u || spots[i].z < spots[best].z) { best = i; id = own; }
  }
  var near = 0.0;
  let here = spots[best];
  for (var i = 0u; i < 9u; i++) {
    if (i == best) { continue; }
    let apart = length(spots[i].xy - here.xy);
    near += exp(-22.0 * (spots[i].z - here.z) / (2.0 * apart));
  }
  return Cell(here.xy * gap, -log(near) / 22.0 * gap, id);
}
fn cells_flow(p: vec2f) -> vec2f {
  let cell = cell_at(p);
  let r = length(cell.middle);
  let push = params.foam.z * (0.7 + 0.6 * cell.id.y) + params.beat.x * 0.10 * step(0.5, fract(cell.id.x * 7.0 + params.beat.y));
  return cell.middle / (r + 0.02) * push * (1.0 - 0.5 * smoothstep(0.02, 0.12, r));
}

// --- Mandala: ink opens from the middle through rings of curls.
fn mandala_flow(p: vec2f) -> vec2f {
  let r = length(p) + 1e-4;
  let out = p / r;
  let folds = params.mandala.x;
  let speed = params.mandala.w;
  let ring = 0.34;
  let j = floor(r / ring);
  let x = fract(r / ring) * TAU * 0.5;
  // Twice the folds further out, where there is room for them.
  let k = folds * select(1.0, 2.0, j > 1.5);
  let way = select(-1.0, 1.0, fract(j * 0.5) < 0.25);
  let a = k * (atan2(p.y, p.x) - params.mandala.y * way) + j * 1.5707963;
  let size = params.mandala.z * speed * (j + 0.5) * ring / k * 1.3 / (1.0 + 0.4 * j);
  let bump = sin(x) * sin(x);
  let slope = sin(2.0 * x) * TAU * 0.5 / ring;
  let radial = -size * bump * k * sin(a) / r;
  let around = -size * slope * cos(a);
  return out * (speed * r / (r + 0.03) + radial) + crossed(out) * around;
}

fn look_flow(look: u32, p: vec2f) -> vec2f {
  switch look {
    case 0u: { return drops_flow(p); }
    case 1u: { return marble_flow(p); }
    case 2u: { return cells_flow(p); }
    case 3u: { return mandala_flow(p); }
    default: { return vec2f(0.0); }
  }
}

// Everything that carries the ink besides the simulated fluid.
fn flow(p: vec2f) -> vec2f {
  let part = share(p);
  var u = vec2f(0.0);
  if (part > 0.0) { u += part * look_flow(u32(params.change.y), p); }
  if (part < 1.0) { u += (1.0 - part) * look_flow(u32(params.change.x), p); }
  u *= params.change.w;

  let d = p - params.focus.xy;
  let r2 = dot(d, d);
  // A build winds the ink up around one spot and slowly draws it in.
  let pull = params.mood.y * params.mood.y;
  if (pull > 0.0) {
    let r = sqrt(r2);
    // Nothing is drawn in from outside the tank, where there is no ink.
    let edge = max(abs(p.x) / tank().x, abs(p.y) / tank().y);
    u = u * (1.0 - 0.65 * pull) + pull * (1.0 - smoothstep(0.55, 1.0, edge)) * (crossed(d) * 0.75 / (r2 + 0.10) - d * 0.16 / (r + 0.12));
  }
  // A drop throws it out again, in a splash with uneven edges.
  if (params.drop.z > 0.0) {
    let a = atan2(d.y, d.x);
    let s = params.drop.w;
    let n = floor(fract(s * 0.37) * 4.0) + 4.0;
    let bent = a + 0.12 * sin(a * 3.0 + s) + 0.35 * sin(sqrt(r2) * 5.0 + s);
    var splash = 1.0 + 0.30 * sin(a * 2.0 + s) * sin(a * 3.0 - s * 1.7)
      + 0.34 * sin(bent * n) + 0.20 * sin(a * (2.0 * n + 3.0) + s * 2.3) + 0.16 * sin(bent * 31.0 - s);
    let mandala = weight_of(MANDALA, part);
    if (mandala > 0.0) {
      let k = params.mandala.x;
      let folded = 1.0 + 0.45 * cos(k * (a - params.mandala.y)) + 0.22 * cos(3.0 * k * (a - params.mandala.y));
      splash = mix(splash, folded, mandala);
    }
    u += d * params.drop.z * splash / (r2 + 0.02);
  }
  // Kicks push only what is right next to them.
  for (var i = 0u; i < 6u; i++) {
    let pop = params.pops[i];
    if (pop.z <= 0.0) { continue; }
    let e = p - pop.xy;
    u += e * pop.z * exp(-dot(e, e) / (pop.w * pop.w));
  }
  let speed = length(u);
  return u * min(1.0, 7.0 / max(speed, 1e-4));
}
