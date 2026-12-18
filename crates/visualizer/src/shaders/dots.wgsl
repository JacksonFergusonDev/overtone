// Particles that add their light to the picture: an instanced square per
// particle, placed by the scene's `place`. Needs rig.wgsl first.

struct Dot {
  @builtin(position) place: vec4f,
  @location(0) corner: vec2f,
  @location(1) light: vec3f,
  @location(2) bokeh: f32,
}

@vertex
fn dots(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Dot {
  let point = place(seeds[i], i);
  // Two triangles of a square, corners from -1 to 1, picked by bit masks so
  // no array is indexed at run time.
  let corner = vec2f(
    select(-1.0, 1.0, ((0x32u >> v) & 1u) == 1u),
    select(-1.0, 1.0, ((0x2cu >> v) & 1u) == 1u));
  if (point.size <= 0.0) {
    return Dot(vec4f(2.0, 2.0, 2.0, 1.0), corner, vec3f(0.0), 0.0);
  }
  let at = point.at + corner * point.size / rig.resolution;
  return Dot(vec4f(at, 0.0, 1.0), corner, point.light, point.bokeh);
}

// A soft dot in focus, widening to an even disc out of focus.
@fragment
fn glow(dot: Dot) -> @location(0) vec4f {
  let r = length(dot.corner);
  let soft = exp(-r * r * 3.2) * 1.9 * ease(1.0, 0.8, r);
  let disc = ease(1.0, 0.86, r) * (0.75 + 0.25 * r * r);
  return vec4f(dot.light * mix(soft, disc, dot.bokeh), 1.0);
}
