// Turns linear light into the final picture, with film color and grain.

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var bloom: texture_2d<f32>;
@group(0) @binding(3) var smooth_clamp: sampler;

struct Corner {
  @builtin(position) place: vec4f,
  @location(0) at: vec2f,
}

@vertex
fn corners(@builtin(vertex_index) i: u32) -> Corner {
  let at = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  return Corner(vec4f(at * 2.0 - 1.0, 0.0, 1.0), vec2f(at.x, 1.0 - at.y));
}

// AgX by Troy Sobotka, in Benjamin Wrensch's polynomial fit (MIT). Bright
// colors lose saturation the way film does instead of clipping to neon.
fn agx(light: vec3f) -> vec3f {
  let inset = mat3x3f(
    0.842479062253094, 0.0423282422610123, 0.0423756549057051,
    0.0784335999999992, 0.878468636469772, 0.0784336,
    0.0792237451477643, 0.0791661274605434, 0.879142973793104);
  let outset = mat3x3f(
    1.19687900512017, -0.0528968517574562, -0.0529716355144438,
    -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
    -0.0990297440797205, -0.0989611768448433, 1.15107367264116);
  var v = clamp((log2(max(inset * light, vec3f(1e-10))) + 12.47393) / 16.5, vec3f(0.0), vec3f(1.0));
  let v2 = v * v;
  let v4 = v2 * v2;
  v = 15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v + 0.4298 * v2 + 0.1191 * v - 0.00232;
  // A steeper, richer look than AgX's flat default.
  v = pow(max(v, vec3f(0.0)), vec3f(1.6));
  let grey = dot(v, vec3f(0.2126, 0.7152, 0.0722));
  v = mix(vec3f(grey), v, 1.65);
  return pow(max(outset * v, vec3f(0.0)), vec3f(2.2));
}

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
