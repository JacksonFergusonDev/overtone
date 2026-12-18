// Particles that add their light to the picture: a square per particle,
// where dots_place.wgsl put it. Needs rig.wgsl first. One pipeline draws
// every scene's particles.

struct Placed {
  at: vec2f,
  size: f32,
  bokeh: f32,
  light: vec4f,
}

@group(1) @binding(0) var<storage, read> placed: array<Placed>;

struct Dot {
  @builtin(position) place: vec4f,
  @location(0) corner: vec2f,
  @location(1) light: vec3f,
  @location(2) bokeh: f32,
}

// A strip of four corners, from -1 to 1.
@vertex
fn dots(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Dot {
  let point = placed[i];
  let corner = vec2f(f32(v & 1u), f32(v >> 1u)) * 2.0 - 1.0;
  if (point.size <= 0.0) {
    return Dot(vec4f(2.0, 2.0, 2.0, 1.0), corner, vec3f(0.0), 0.0);
  }
  let at = point.at + corner * point.size / rig.resolution;
  return Dot(vec4f(at, 0.0, 1.0), corner, point.light.rgb, point.bokeh);
}

// A soft dot in focus, widening to an even disc out of focus.
@fragment
fn speck(dot_: Dot) -> @location(0) vec4f {
  let r = length(dot_.corner);
  let soft = exp(-r * r * 3.2) * 1.9 * ease(1.0, 0.8, r);
  let disc = ease(1.0, 0.86, r) * (0.75 + 0.25 * r * r);
  return vec4f(dot_.light * mix(soft, disc, dot_.bokeh), 1.0);
}
