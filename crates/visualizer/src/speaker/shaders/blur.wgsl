// Depth of field for the speaker, at half size: each pixel gathers the
// picture around it as far as its own blur reaches.

@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var smooth_clamp: sampler;
@group(0) @binding(3) var blurred: texture_storage_2d<rgba16float, write>;

const MOST_TAPS: u32 = 16u;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(params.size.zw);
  if (any(id.xy >= size)) { return; }
  let uv = (vec2f(id.xy) + 0.5) / params.size.zw;
  let center = textureSampleLevel(scene, smooth_clamp, uv, 0.0);
  let height = params.size.y;
  let radius = abs(center.a) * height;
  var sum = center.rgb;
  var total = 1.0;
  // Enough taps to cover the disc without gaps, and no more.
  let taps = u32(clamp(ceil(radius * radius * 0.25), 6.0, f32(MOST_TAPS)));
  let count = f32(taps);
  // A fixed turn per pixel breaks up the rings without crawling.
  let turn = fract(52.9829189 * fract(dot(vec2f(id.xy) + 0.5, vec2f(0.06711056, 0.00583715)))) * TAU;
  for (var i = 0u; i < taps; i++) {
    let r = sqrt((f32(i) + 0.5) / count) * radius;
    let a = f32(i) * 2.39996323 + turn;
    let tap = textureSampleLevel(scene, smooth_clamp, uv + vec2f(cos(a), sin(a)) * r / params.size.xy, 0.0);
    // Something behind this pixel can't blur over it by more than this
    // pixel's own blur; something in front spreads as far as its own.
    let reach = select(abs(tap.a), min(abs(tap.a), abs(center.a)), tap.a > center.a);
    let weight = clamp(reach * height - r + 1.0, 0.0, 1.0);
    sum += tap.rgb * weight;
    total += weight;
  }
  textureStore(blurred, id.xy, vec4f(sum / total, center.a));
}
