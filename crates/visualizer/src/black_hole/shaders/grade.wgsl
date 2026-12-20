// Turns the picture's light into the final picture, with film color and grain.

@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var bloom: texture_2d<f32>;

// The shared glow adds about twice the light of the page's, with the same
// spread.
const BLOOM: f32 = 0.5;

@fragment
fn develop(corner: Corner) -> @location(0) vec4f {
  let size = params.size.xy;
  let side = min(size.x, size.y);
  let c = (corner.at - 0.5) * size / side;
  let r = length(c);
  let outward = c / max(r, 1e-4);
  // The drop sends a gravitational wave through the picture itself. It
  // stretches space one way while squeezing it the other.
  let wave = params.drop.y * exp(-params.drop.x * 1.5);
  let behind = params.drop.x * 1.25 - r;
  let ripple = sin(behind * 34.0) * smoothstep(0.0, 0.07, behind) * exp(-max(behind, 0.0) * 4.5);
  let stretch = 0.7 + 0.5 * cos(2.0 * atan2(c.y, c.x + 1e-5) + params.drop.z);
  let bend = outward * ripple * stretch * wave * 0.016 * smoothstep(0.08, 0.22, r);
  let at = corner.at - bend * side / size;
  let split = (outward * r * r * 0.0016 + bend * 0.07) * side / size;
  var light = vec3f(
    textureSampleLevel(picture, smooth_clamp, at - split, 0.0).r,
    textureSampleLevel(picture, smooth_clamp, at, 0.0).g,
    textureSampleLevel(picture, smooth_clamp, at + split, 0.0).b);
  light += textureSampleLevel(bloom, smooth_clamp, at, 0.0).rgb * BLOOM;
  light *= 1.0 - params.mood.w * 0.45 * smoothstep(0.22, 0.85, r);
  light *= 1.0 - 0.45 * smoothstep(0.35, 1.15, r);
  var graded = agx(light * 1.4, params.drop.w);
  let grain = fract(52.9829189 * fract(dot(corner.place.xy + 5.588 * (floor(params.time.x * 24.0) % 64.0), vec2f(0.06711056, 0.00583715)))) - 0.5;
  graded += grain * (0.0025 + 0.02 * sqrt(graded) * (1.0 - min(graded, vec3f(1.0))));
  return vec4f(max(graded, vec3f(0.0)), 1.0);
}
