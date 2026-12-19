// The CRT's face: glass, graticule, bezel, the beam, and its afterglow.
// Needs common.wgsl first.

@group(3) @binding(0) var beam_now: texture_2d<f32>;
@group(3) @binding(1) var glow_now: texture_2d<f32>;

@fragment
fn draw_face(corner: Corner) -> @location(0) vec4f {
  let uv = vec2f(corner.at.x, 1.0 - corner.at.y);
  let centered = uv * 2.0 - 1.0;
  let curved = curved_at(uv);
  let edge = glass_edge(curved);
  let px = 2.0 / max(rig.resolution.y, 1.0);
  let inside = 1.0 - smoothstep(-px, px, edge);

  let q = scope_at(curved);

  // The graticule is etched inside the glass and lit from its edge by a
  // steady, warm lamp: the look's accent, never moved by the music.
  // Distances are in pixels across each axis, so lines are even both ways.
  let pixel = 2.0 / max(rig.resolution, vec2f(1.0));
  let grid = q * vec2f(5.0, 4.0);
  let major2 = abs(fract(grid + 0.5) - 0.5) * vec2f(0.94 / 5.0, 0.91 / 4.0) / pixel;
  let major = max(1.0 - smoothstep(0.0, 1.8, major2.x), 1.0 - smoothstep(0.0, 1.8, major2.y));
  let axis2 = abs(q) * vec2f(0.94, 0.91) / pixel;
  let axes = max(1.0 - smoothstep(0.0, 2.1, axis2.x), 1.0 - smoothstep(0.0, 2.1, axis2.y));
  // Five ticks per division along the center axes, each 1% of the height.
  let sub2 = abs(fract(grid * 5.0 + 0.5) - 0.5) * vec2f(0.94 / 25.0, 0.91 / 20.0) / pixel;
  let tick_reach = 0.01 * rig.resolution.y;
  let ticks = max(
    (1.0 - smoothstep(0.0, 1.3, sub2.x)) * (1.0 - smoothstep(tick_reach, tick_reach + 1.5, axis2.y)),
    (1.0 - smoothstep(0.0, 1.3, sub2.y)) * (1.0 - smoothstep(tick_reach, tick_reach + 1.5, axis2.x)));
  let lamp = by_look(vec3f(1.0, 0.60, 0.26), vec3f(1.0, 0.62, 0.30), vec3f(1.0, 0.58, 0.24));
  // Brighter toward the lamp along the bottom edge, as edge-lit glass is.
  let lamp_fall = 0.8 + 0.3 * ease(1.0, -1.0, q.y);
  let graticule = lamp * lamp_fall * (major * 0.085 + max(axes * 0.11, ticks * 0.12));

  // The dark phosphor coat, a soft reflection of the room on the curved
  // glass, and the shadow the bezel throws onto its edge.
  let vignette_at = q * vec2f(0.62, 0.70);
  let vignette = exp(-dot(vignette_at, vignette_at));
  let coat = phosphor() * vec3f(0.018, 0.013, 0.016) * (0.45 + 0.75 * vignette);
  let g = (q - vec2f(-0.48, 0.56)) * vec2f(1.0, 1.7);
  let reflection = vec3f(0.80, 0.86, 0.95) * exp(-dot(g, g) * 1.3) * 0.035;
  let bezel_shadow = 1.0 - 0.75 * exp(edge * 26.0);
  let beam_light = textureSampleLevel(beam_now, smooth_clamp, corner.at, 0.0).rgb;
  let afterglow = textureSampleLevel(glow_now, smooth_clamp, corner.at, 0.0).rgb * scope.trace.z;
  let screen = (coat + graticule) * bezel_shadow + reflection + beam_light + afterglow;

  // The bezel: dark graphite lit from above, with a bevel that catches the
  // light along the top of the opening and the phosphor's light all round.
  let above = centered.y * 0.5 + 0.5;
  let graphite = vec3f(0.010, 0.011, 0.013) * (0.6 + 0.9 * above);
  let bevel = exp(-max(edge, 0.0) * 160.0) * smoothstep(-0.2, 1.0, centered.y);
  let lip = exp(-max(edge, 0.0) * 60.0);
  let bezel = graphite + vec3f(0.10, 0.10, 0.11) * bevel * 0.6 + phosphor() * lip * 0.012;

  return vec4f(mix(bezel, screen, inside), 1.0);
}
