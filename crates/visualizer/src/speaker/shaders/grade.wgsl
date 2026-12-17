// The finished picture: the speaker and the air, plus bloom, graded like
// film, with a vignette and fine grain.

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var bloom: texture_2d<f32>;
@group(0) @binding(3) var smooth_clamp: sampler;

// The shared glow adds about twice the light of the page's.
const BLOOM: f32 = 0.5;

@fragment
fn develop(corner: Corner) -> @location(0) vec4f {
  var light = textureSampleLevel(picture, smooth_clamp, corner.at, 0.0).rgb;
  light += textureSampleLevel(bloom, smooth_clamp, corner.at, 0.0).rgb * BLOOM;
  let c = (corner.at - 0.5) * vec2f(params.size.x / max(params.size.y, 1.0), 1.0);
  light *= 1.0 - 0.35 * smoothstep(0.4, 1.1, length(c));
  var graded = agx(light);
  let grain = fract(52.9829189 * fract(dot(corner.place.xy + 5.588 * (floor(params.time.x * 24.0) % 64.0), vec2f(0.06711056, 0.00583715)))) - 0.5;
  graded += grain * (0.0025 + 0.02 * sqrt(graded) * (1.0 - graded));
  return vec4f(max(graded, vec3f(0.0)), 1.0);
}
