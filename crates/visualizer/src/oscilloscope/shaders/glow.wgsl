// The phosphor's afterglow: this frame's beam mixed into last frame's glow,
// so a trace that repeats builds up and one that wanders stays faint. Needs
// common.wgsl first. Writes a target half the picture's size.

@group(3) @binding(0) var beam_now: texture_2d<f32>;
@group(3) @binding(1) var glow_before: texture_2d<f32>;

@fragment
fn settle_glow(corner: Corner) -> @location(0) vec4f {
  let now = textureSampleLevel(beam_now, smooth_clamp, corner.at, 0.0).rgb;
  let before = textureSampleLevel(glow_before, smooth_clamp, corner.at, 0.0).rgb;
  return vec4f(mix(now, before, scope.trace.y), 1.0);
}

// Draws the previous picture's glow into a new one of another size.
@fragment
fn carry_glow(corner: Corner) -> @location(0) vec4f {
  return vec4f(textureSampleLevel(glow_before, smooth_clamp, corner.at, 0.0).rgb, 1.0);
}
