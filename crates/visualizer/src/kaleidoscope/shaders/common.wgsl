// The Kaleidoscope's values, which both of its passes read. Needs screen.wgsl
// and rig.wgsl first.

const PI = 3.14159265359;
const SNARES = 3u;
const HATS = 4u;
const FOLDS = 4u;
const RINGS = 128u;
const TOPS = 32u;

// Matches `Params` in gpu.rs.
struct Params {
  // Normals of the two mirrors that cut the quarter plane into sectors.
  mirrors: vec4f,
  // Cosine and sine of the turn between inner folds, and the width of a
  // sector in radians.
  turn: vec3f,
  // The top of the tallest block, where a ray starts.
  ceiling: f32,
  // Size of a block with its share of the seam, how far every other row is
  // shifted, and the seam's width.
  cell: vec4f,
  light: vec3f,
  glow: f32,
  accent: vec3f,
  metal: vec3f,
  mids: f32,
  // The camera's lean, its height over the floor, and how much fits on screen.
  eye: vec4f,
  // Direction of the lamp, as a cosine and sine.
  lamp: vec2f,
  highs: f32,
  drain: f32,
  // The distance the last ring stands for, and how far a ray may travel
  // sideways between looks at `tops`.
  reach: f32,
  stride: f32,
  // Per inner fold: where its two mirrors stand.
  folds: array<vec4f, FOLDS>,
  // Per clap: how far out it is, its strength, and which spokes.
  claps: array<vec4f, SNARES>,
  // Per hat: which blocks, and how brightly.
  glints: array<vec4f, HATS>,
  // From the middle out: height, how much heights differ, the light under
  // the blocks, and the accent light of passing waves.
  rings: array<vec4f, RINGS>,
  // Four to a vector, a height that no block near each ring reaches.
  tops: array<vec4f, TOPS>,
}

@group(1) @binding(0) var<uniform> scene: Params;
