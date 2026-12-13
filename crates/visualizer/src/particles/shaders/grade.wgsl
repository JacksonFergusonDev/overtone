// Turns linear light into the final picture, with film color and grain.

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var bloom: texture_2d<f32>;
@group(0) @binding(3) var smooth_clamp: sampler;

@fragment
fn develop(corner: Corner) -> @location(0) vec4f {
  let at = corner.at;
  let sharp = textureSampleLevel(picture, smooth_clamp, at, 0.0).rgb;
  let glow = textureSampleLevel(bloom, smooth_clamp, at, 0.0).rgb;
  var light = sharp * 0.86 + glow * 0.30;
  let off = (at - 0.5) * vec2f(params.size.x / params.size.y, 1.0);
  light *= 1.0 - 0.32 * smoothstep(0.3, 1.0, length(off));
  var graded = agx(light);
  let noise = fract(52.9829189 * fract(dot(corner.place.xy + 5.588 * (floor(params.time.x * 24.0) % 64.0), vec2f(0.06711056, 0.00583715)))) - 0.5;
  graded += noise * (0.0025 + 0.02 * sqrt(graded) * (1.0 - graded));
  return vec4f(max(graded, vec3f(0.0)), 1.0);
}
