// The transition between visualizers: the light of the picture you left moves
// into the places where the new picture is lit.
//
// Light is treated as matter. Both pictures are measured on a small grid, and
// `rows` and `columns` find the way to carry the old picture's light to the new one's that
// moves it the least (optimal transport, by Sinkhorn's method). That gives
// every place in the old picture somewhere to go, and every place in the new
// one somewhere to come from, along paths that don't cross. Both pictures are
// then drawn along those paths at once, so that at every moment the two are lit
// in the same places, and one can take over from the other without being seen
// on top of it.
//
// Needs screen.wgsl first. The pictures load as linear light.

struct Params {
  resolution: vec2f,
  // Columns and rows of the grid that the light is measured on.
  grid: vec2f,
  // 0 to 1 over the transition.
  progress: f32,
  // How much of this frame's measurement to take, 1 for all of it.
  follow: f32,
  // The level of the soft pictures that the grid measures.
  level: f32,
  // 0 leaves the light where it is, and 1 moves it.
  motion: f32,
}

@group(0) @binding(0) var old_picture: texture_2d<f32>;
@group(0) @binding(1) var new_picture: texture_2d<f32>;
@group(0) @binding(2) var<uniform> p: Params;
@group(0) @binding(3) var linear: sampler;
// Each picture at half its size, a quarter, and so on.
@group(0) @binding(4) var old_soft: texture_2d<f32>;
@group(0) @binding(5) var new_soft: texture_2d<f32>;
// Where the light goes, as shares of the picture's size: from each place in the
// old picture in xy, and back from each place in the new one in zw.
@group(0) @binding(6) var paths: texture_2d<f32>;
@group(0) @binding(7) var paths_out: texture_storage_2d<rgba16float, write>;
// The light in each cell of the old picture and the new, and last their sums.
@group(0) @binding(8) var<storage, read_write> light: array<vec4f>;
// Sinkhorn's potentials: old to new, new to old, old to itself, new to itself.
@group(0) @binding(9) var<storage, read_write> potential: array<vec4f>;
@group(0) @binding(10) var<storage, read_write> across: array<vec4f>;
@group(0) @binding(11) var<storage, read_write> middle: array<vec4f>;
@group(0) @binding(12) var halve_from: texture_2d<f32>;
@group(0) @binding(13) var halve_to: texture_storage_2d<rgba16float, write>;

struct Reach {
  // How far light is spread while solving, in cells.
  cells: f32,
}
@group(1) @binding(0) var<uniform> reach: Reach;

// The share of the light that lies evenly over the whole picture. It keeps the
// dark parts where they are and gives every place somewhere to go.
const EVEN: f32 = 0.04;

fn luma(c: vec3f) -> f32 {
  return dot(max(c, vec3f(0.0)), vec3f(0.2126, 0.7152, 0.0722));
}

@compute @workgroup_size(8, 8)
fn halve(@builtin(global_invocation_id) id: vec3u) {
  let size = textureDimensions(halve_to);
  if (any(id.xy >= size)) {
    return;
  }
  let uv = (vec2f(id.xy) + 0.5) / vec2f(size);
  let texel = 1.0 / vec2f(textureDimensions(halve_from));
  var sum = textureSampleLevel(halve_from, linear, uv, 0.0).rgb * 4.0;
  sum += textureSampleLevel(halve_from, linear, uv + vec2f(-1.0, -1.0) * texel, 0.0).rgb;
  sum += textureSampleLevel(halve_from, linear, uv + vec2f(1.0, -1.0) * texel, 0.0).rgb;
  sum += textureSampleLevel(halve_from, linear, uv + vec2f(-1.0, 1.0) * texel, 0.0).rgb;
  sum += textureSampleLevel(halve_from, linear, uv + vec2f(1.0, 1.0) * texel, 0.0).rgb;
  textureStore(halve_to, id.xy, vec4f(sum / 8.0, 1.0));
}

// Measures the light in each cell. The power makes the brightest things count
// most, so that light heads for a trace and not for the glow of the glass
// around it.
@compute @workgroup_size(8, 8)
fn measure(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(p.grid);
  if (any(id.xy >= size)) {
    return;
  }
  let uv = (vec2f(id.xy) + 0.5) / p.grid;
  let now = pow(vec2f(
    luma(textureSampleLevel(old_soft, linear, uv, p.level).rgb),
    luma(textureSampleLevel(new_soft, linear, uv, p.level).rgb)), vec2f(1.2));
  let at = id.y * size.x + id.x;
  light[at] = vec4f(mix(light[at].xy, now, p.follow), 0.0, 0.0);
}

@compute @workgroup_size(1)
fn total() {
  let cells = u32(p.grid.x) * u32(p.grid.y);
  var sum = vec2f(0.0);
  for (var i = 0u; i < cells; i++) {
    sum += light[i].xy;
  }
  light[cells] = vec4f(sum, 0.0, 0.0);
}

// The logarithm of the share of each picture's light in a cell.
fn share_of(at: u32) -> vec2f {
  let cells = u32(p.grid.x) * u32(p.grid.y);
  let sums = max(light[cells].xy, vec2f(1e-6));
  return log(max(light[at].xy / sums * (1.0 - EVEN) + EVEN / p.grid.x / p.grid.y, vec2f(1e-12)));
}

// Rows of one step of Sinkhorn's method: a soft maximum of the potentials,
// less the square of the distance. Working with logarithms keeps light that
// has to cross the whole picture from vanishing in rounding.
@compute @workgroup_size(8, 8)
fn rows(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(p.grid);
  if (any(id.xy >= size)) {
    return;
  }
  let spread = 2.0 * reach.cells * reach.cells;
  let row = id.y * size.x;
  var top = vec4f(-1e30);
  for (var i = 0u; i < size.x; i++) {
    let d = f32(i) - f32(id.x);
    top = max(top, potential[row + i].yxzw - d * d);
  }
  var sum = vec4f(0.0);
  var mean = vec4f(0.0);
  for (var i = 0u; i < size.x; i++) {
    let d = f32(i) - f32(id.x);
    let weight = exp((potential[row + i].yxzw - d * d - top) / spread);
    sum += weight;
    mean += weight * d;
  }
  across[row + id.x] = top + spread * log(sum);
  middle[row + id.x] = mean / sum;
}

// Columns of the same step, which completes it.
@compute @workgroup_size(8, 8)
fn columns(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(p.grid);
  if (any(id.xy >= size)) {
    return;
  }
  let spread = 2.0 * reach.cells * reach.cells;
  var top = vec4f(-1e30);
  for (var i = 0u; i < size.y; i++) {
    let d = f32(i) - f32(id.y);
    top = max(top, across[i * size.x + id.x] - d * d);
  }
  var sum = vec4f(0.0);
  for (var i = 0u; i < size.y; i++) {
    let d = f32(i) - f32(id.y);
    sum += exp((across[i * size.x + id.x] - d * d - top) / spread);
  }
  let at = id.y * size.x + id.x;
  let wanted = spread * share_of(at).xyxy - (top + spread * log(sum));
  potential[at] = 0.5 * (potential[at] + wanted);
}

// Where the light of each cell goes on average, less where it would go if it
// were only being spread, which leaves equal pictures alone. After `rows`.
@compute @workgroup_size(8, 8)
fn lead(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(p.grid);
  if (any(id.xy >= size)) {
    return;
  }
  let spread = 2.0 * reach.cells * reach.cells;
  var top = vec4f(-1e30);
  for (var i = 0u; i < size.y; i++) {
    let d = f32(i) - f32(id.y);
    top = max(top, across[i * size.x + id.x] - d * d);
  }
  var sum = vec4f(0.0);
  var x = vec4f(0.0);
  var y = vec4f(0.0);
  for (var i = 0u; i < size.y; i++) {
    let d = f32(i) - f32(id.y);
    let weight = exp((across[i * size.x + id.x] - d * d - top) / spread);
    sum += weight;
    x += weight * middle[i * size.x + id.x];
    y += weight * d;
  }
  x /= sum;
  y /= sum;
  let from_old = vec2f(x.x - x.z, y.x - y.z) / p.grid;
  let from_new = vec2f(x.y - x.w, y.y - y.w) / p.grid;
  textureStore(paths_out, id.xy, vec4f(from_old, from_new));
}

// A smooth curve through a picture's pixels, where plain filtering would show
// their squares: a cubic B-spline from four filtered reads.
fn smoothly(t: texture_2d<f32>, uv: vec2f, level: f32) -> vec4f {
  let size = vec2f(textureDimensions(t, i32(level)));
  let at = uv * size - 0.5;
  let base = floor(at);
  let f = at - base;
  let g = 1.0 - f;
  let w0 = g * g * g / 6.0;
  let w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
  let w3 = f * f * f / 6.0;
  let w2 = 1.0 - w0 - w1 - w3;
  let low = w0 + w1;
  let high = w2 + w3;
  let a = (base - 0.5 + w1 / low) / size;
  let b = (base + 1.5 + w3 / high) / size;
  return textureSampleLevel(t, linear, a, level) * low.x * low.y
    + textureSampleLevel(t, linear, vec2f(b.x, a.y), level) * high.x * low.y
    + textureSampleLevel(t, linear, vec2f(a.x, b.y), level) * low.x * high.y
    + textureSampleLevel(t, linear, b, level) * high.x * high.y;
}

// How far a picture softens on its way, as a share of its height.
const SOFTNESS: f32 = 0.022;
// How much light thins out where it spreads. 1 would keep the amount of light
// exactly, and 0 its brightness.
const THIN: f32 = 0.5;

fn ease(a: f32, b: f32, x: f32) -> f32 {
  let t = clamp((x - a) / (b - a), 0.0, 1.0);
  return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

// How far the light is along its way.
fn travel() -> f32 {
  return ease(0.0, 1.0, p.progress);
}

// The new picture's share. The handover is short, and in the middle, where both
// pictures are softest and lit in the same places.
fn share() -> f32 {
  return ease(0.36, 0.64, p.progress);
}

// How soft a picture is, in halvings of its size.
fn softness(fresh: bool) -> f32 {
  let most = log2(max(p.resolution.y * SOFTNESS, 1.0));
  return most * select(ease(0.0, 0.55, p.progress), 1.0 - ease(0.45, 1.0, p.progress), fresh);
}

// How far from an edge the picture is held by it, as a share of its size.
const EDGE: f32 = 0.08;

struct Carried {
  @builtin(position) place: vec4f,
  @location(0) at: vec2f,
  @location(1) gain: f32,
  @location(2) @interpolate(flat) fresh: u32,
}

// Squares of the mesh for each cell of the grid.
const FINE: f32 = 2.0;

fn path(uv: vec2f, fresh: bool) -> vec2f {
  let both = smoothly(paths, uv, 0.0);
  // Light may slide along an edge of the picture but not leave it, or its last
  // pixels would smear over the gap.
  let edge = smoothstep(vec2f(0.0), vec2f(EDGE), min(uv, 1.0 - uv));
  return select(both.xy, both.zw, fresh) * edge * p.motion;
}

// One picture, carried along its paths: the old one away from where it was,
// the new one into its place.
@vertex
fn carry(@builtin(vertex_index) v: u32, @builtin(instance_index) which: u32) -> Carried {
  let fresh = which == 1u;
  // A ring of squares around the picture holds its edges, so that nothing
  // empty shows where the light pulls away from them.
  let squares = vec2i(p.grid * FINE);
  let square = i32(v / 6u);
  let corner = array<vec2i, 6>(
    vec2i(0, 0), vec2i(1, 0), vec2i(0, 1),
    vec2i(0, 1), vec2i(1, 0), vec2i(1, 1))[v % 6u];
  let at = vec2i(square % (squares.x + 2), square / (squares.x + 2)) + corner - 1;
  let held = clamp(at, vec2i(0), squares);
  let uv = vec2f(held) / vec2f(squares);
  let outside = vec2f(at - held) * 0.5;
  let along = select(travel(), 1.0 - travel(), fresh);
  let to = uv + path(uv, fresh) * along + outside;
  // How much the picture is spread out here.
  let h = 1.0 / p.grid;
  let dx = vec2f(1.0, 0.0) + (path(uv + vec2f(h.x, 0.0), fresh) - path(uv - vec2f(h.x, 0.0), fresh)) * along / (2.0 * h.x);
  let dy = vec2f(0.0, 1.0) + (path(uv + vec2f(0.0, h.y), fresh) - path(uv - vec2f(0.0, h.y), fresh)) * along / (2.0 * h.y);
  let area = max(dx.x * dy.y - dx.y * dy.x, 0.05);
  let gain = clamp(pow(area, -THIN), 0.1, 1.5);
  return Carried(vec4f(to.x * 2.0 - 1.0, 1.0 - to.y * 2.0, 0.0, 1.0), uv, gain, which);
}

fn soften(sharp: texture_2d<f32>, soft: texture_2d<f32>, uv: vec2f, blur: f32) -> vec3f {
  let clear = textureSampleLevel(sharp, linear, uv, 0.0).rgb;
  if (blur <= 0.0) {
    return clear;
  }
  let last = f32(textureNumLevels(soft)) - 1.0;
  let level = clamp(blur - 1.0, 0.0, last);
  let low = floor(level);
  let blurred = mix(
    smoothly(soft, uv, low).rgb,
    smoothly(soft, uv, min(low + 1.0, last)).rgb,
    level - low);
  return mix(clear, blurred, min(blur, 1.0));
}

@fragment
fn shine(in: Carried) -> @location(0) vec4f {
  if (in.fresh == 1u) {
    return vec4f(soften(new_picture, new_soft, in.at, softness(true)) * in.gain * share(), share());
  }
  return vec4f(soften(old_picture, old_soft, in.at, softness(false)) * in.gain * (1.0 - share()), 1.0 - share());
}
