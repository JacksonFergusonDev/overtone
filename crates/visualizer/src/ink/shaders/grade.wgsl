// Turns linear light into the final picture.

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var bloom: texture_2d<f32>;
@group(0) @binding(3) var smooth_clamp: sampler;

// Khronos's PBR Neutral tone mapper: pigments keep their exact hue until they
// are nearly white, where film would wash them out.
fn neutral(light: vec3f) -> vec3f {
  let start = 0.8 - 0.04;
  let low = min(light.r, min(light.g, light.b));
  let offset = select(0.04, low - 6.25 * low * low, low < 0.08);
  var color = light - offset;
  let peak = max(color.r, max(color.g, color.b));
  if (peak < start) { return color; }
  let d = 1.0 - start;
  let new_peak = 1.0 - d * d / (peak + d - start);
  color *= new_peak / peak;
  return mix(vec3f(new_peak), color, 1.0 / (0.15 * (peak - new_peak) + 1.0));
}

@fragment
fn develop(corner: Corner) -> @location(0) vec4f {
  let at = corner.at;
  let sharp = textureSampleLevel(picture, smooth_clamp, at, 0.0).rgb;
  let glow = textureSampleLevel(bloom, smooth_clamp, at, 0.0).rgb;
  var light = sharp * 0.94 + glow * 0.10;
  let off = (at - 0.5) * 2.0;
  light *= 1.0 - 0.22 * smoothstep(0.5, 1.4, length(off));
  var graded = neutral(light);
  // Fine grain, which also keeps slow gradients from banding.
  let noise = fract(52.9829189 * fract(dot(corner.place.xy + 5.588 * (params.time.z % 64.0), vec2f(0.06711056, 0.00583715)))) - 0.5;
  graded += noise * 0.010 * (0.3 + sqrt(max(graded, vec3f(0.0))));
  return vec4f(max(graded, vec3f(0.0)), 1.0);
}
