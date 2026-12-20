// Turns linear light into the final picture, with film color and grain.

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var bloom: texture_2d<f32>;
@group(0) @binding(3) var smooth_clamp: sampler;

// Enlarges the picture with a Catmull-Rom curve, which keeps specks crisper
// than blending neighbors. At the same size it returns the picture as it is.
fn enlarged(at: vec2f) -> vec3f {
  let size = vec2f(textureDimensions(picture));
  let middle = floor(at * size - 0.5) + 0.5;
  let f = at * size - middle;
  let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
  let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
  let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
  let w3 = f * f * (-0.5 + 0.5 * f);
  // The sampler blends the middle two, so 9 samples do the work of 16.
  let inner = w1 + w2;
  var x = array<f32, 3>(middle.x - 1.0, middle.x + w2.x / inner.x, middle.x + 2.0);
  var y = array<f32, 3>(middle.y - 1.0, middle.y + w2.y / inner.y, middle.y + 2.0);
  var across = array<f32, 3>(w0.x, inner.x, w3.x);
  var down = array<f32, 3>(w0.y, inner.y, w3.y);
  var sum = vec3f(0.0);
  for (var j = 0; j < 3; j++) {
    for (var i = 0; i < 3; i++) {
      sum += textureSampleLevel(picture, smooth_clamp, vec2f(x[i], y[j]) / size, 0.0).rgb * across[i] * down[j];
    }
  }
  return max(sum, vec3f(0.0));
}
@fragment
fn develop(corner: Corner) -> @location(0) vec4f {
  let at = corner.at;
  let sharp = enlarged(at);
  let glow = textureSampleLevel(bloom, smooth_clamp, at, 0.0).rgb;
  var light = sharp * 0.86 + glow * 0.30;
  let off = (at - 0.5) * vec2f(params.size.x / params.size.y, 1.0);
  light *= 1.0 - 0.32 * smoothstep(0.3, 1.0, length(off));
  var graded = agx(light, params.frame_x.w);
  let noise = fract(52.9829189 * fract(dot(corner.place.xy + 5.588 * (floor(params.time.x * 24.0) % 64.0), vec2f(0.06711056, 0.00583715)))) - 0.5;
  graded += noise * (0.0025 + 0.02 * sqrt(graded) * (1.0 - min(graded, vec3f(1.0))));
  return vec4f(max(graded, vec3f(0.0)), 1.0);
}
