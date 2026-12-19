// Places every particle once per frame, for dots.wgsl to draw. Needs
// rig.wgsl and the scene's `place` first.

struct Placed {
  at: vec2f,
  size: f32,
  bokeh: f32,
  light: vec4f,
}

@group(2) @binding(0) var<storage, read_write> placed: array<Placed>;

@compute @workgroup_size(64)
fn place_dots(@builtin(global_invocation_id) id: vec3u) {
  let i = id.x;
  if (i >= arrayLength(&placed)) {
    return;
  }
  let point = place(seeds[i], i);
  placed[i] = Placed(point.at, point.size, point.bokeh, vec4f(point.light, 0.0));
}
