// The Kaleidoscope's values, which all of its passes read. Needs screen.wgsl
// and rig.wgsl first.

const HATS = 6u;
const FOLDS = 4u;
const RINGS = 128u;
const TOPS = 32u;
const SIDE = 32;
const LAYERS = 6u;
const LAYER = 0.22;

// Matches `Params` in gpu.rs.
struct Params {
  // Normals of the two mirrors that cut the quarter plane into sectors.
  mirrors: vec4f,
  // Cosine and sine of the turn between inner folds.
  turn: vec2f,
  // The top of the tallest block, where a ray starts.
  ceiling: f32,
  // How round the blocks are, from square corners to columns.
  round: f32,
  // Size of a block with its share of the seam, how far every other row is
  // shifted, and the seam's width.
  cell: vec4f,
  light: vec3f,
  glow: f32,
  accent: vec3f,
  highs: f32,
  metal: vec3f,
  drain: f32,
  // The camera: where it stands, and its axes. The length of its lens comes
  // after the first, and the height it turns about after the second.
  eye: vec3f,
  lens: f32,
  right: vec3f,
  focus: f32,
  up: vec3f,
  fire: f32,
  ahead: vec3f,
  embers: f32,
  // Direction of the lamp, as a cosine and sine.
  lamp: vec2f,
  // How bright the beam on the heart is, and how tall.
  beam: vec2f,
  // The distance the last ring stands for, and how far a ray may travel
  // sideways between looks at `tops`.
  reach: f32,
  stride: f32,
  // How big the last drop was, and how long ago.
  drop_strength: f32,
  drop_age: f32,
  // Per inner fold: where its two mirrors stand.
  folds: array<vec4f, FOLDS>,
  // Per burst of sparks: where it starts, its age, and its strength.
  sparks: array<vec4f, HATS>,
  // From the middle out: height, how much heights differ, the light under
  // the blocks, and how far the hits move them.
  rings: array<vec4f, RINGS>,
  // Four to a vector, a height that no block near each ring reaches.
  tops: array<vec4f, TOPS>,
}

// One block in one layer of the wall. Matches `Part` in wall.rs.
struct Part {
  // How far it is thrown up, how far it floats over its seat, and the slope
  // of its top.
  stand: vec4f,
  // Warm light around it, accent light, the glow of its inlay, and a random
  // number.
  lit: vec4f,
}

@group(1) @binding(0) var<uniform> scene: Params;
@group(1) @binding(1) var<storage, read> wall: array<Part>;

fn ring_at(r: f32) -> vec4f {
  let x = min(r / scene.reach, 1.0) * f32(RINGS - 1u);
  let i = min(u32(x), RINGS - 2u);
  return mix(scene.rings[i], scene.rings[i + 1u], x - f32(i));
}

// The direction a pixel looks in, not normalized: one lens length ahead.
fn look_through(at: vec2f) -> vec3f {
  let size = rig.resolution;
  let screen = vec2f(at.x - 0.5, 0.5 - at.y) * size * 2.0 / min(size.x, size.y);
  return scene.ahead * scene.lens + scene.right * screen.x + scene.up * screen.y;
}
