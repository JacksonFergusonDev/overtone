// Turns linear HDR light into the final picture with film color and grain,
// as WebGL's filmGrade did. Needs rig.wgsl first (and screen.wgsl, for AgX). A scene's grade reads its
// picture and bloom from group 2.

@group(2) @binding(0) var picture: texture_2d<f32>;
@group(2) @binding(1) var bloom: texture_2d<f32>;

// Interleaved gradient noise, from 0 to 1.
fn grain(at: vec2f) -> f32 {
  return fract(52.9829189 * fract(dot(at, vec2f(0.06711056, 0.00583715))));
}

// Graded linear light with grain that changes 24 times a second. Write it
// to an sRGB target. `pixel` counts from the top left, so the grain is
// WebGL's upside down, which looks the same.
fn develop(light: vec3f, pixel: vec2f) -> vec3f {
  // A little flatter than the native visualizers, as WebGL had it.
  var graded = agx_look(light, 1.55, 1.62, rig.headroom);
  let noise = grain(pixel + 5.588 * modulo(floor(rig.time * 24.0), 64.0)) - 0.5;
  graded += noise * (0.0025 + 0.02 * sqrt(graded) * (1.0 - min(graded, vec3f(1.0))));
  return max(graded, vec3f(0.0));
}

// The picture at `uv`, in linear light.
fn picture_at(uv: vec2f) -> vec3f {
  return textureSampleLevel(picture, smooth_clamp, uv, 0.0).rgb;
}

// The bloom at `uv`, in linear light.
fn bloom_at(uv: vec2f) -> vec3f {
  return textureSampleLevel(bloom, smooth_clamp, uv, 0.0).rgb;
}
