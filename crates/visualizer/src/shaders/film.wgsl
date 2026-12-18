// Turns linear HDR light into the final picture with film color and grain,
// as WebGL's filmGrade did. Needs rig.wgsl first. A scene's grade reads its
// picture and bloom from group 2.

@group(2) @binding(0) var picture: texture_2d<f32>;
@group(2) @binding(1) var bloom: texture_2d<f32>;

// AgX by Troy Sobotka, in Benjamin Wrensch's polynomial fit (MIT). Bright
// colors lose saturation the way film does instead of clipping to neon.
fn film_agx(light: vec3f) -> vec3f {
  let inset = mat3x3f(
    0.842479062253094, 0.0423282422610123, 0.0423756549057051,
    0.0784335999999992, 0.878468636469772, 0.0784336,
    0.0792237451477643, 0.0791661274605434, 0.879142973793104);
  let outset = mat3x3f(
    1.19687900512017, -0.0528968517574562, -0.0529716355144438,
    -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
    -0.0990297440797205, -0.0989611768448433, 1.15107367264116);
  var v = inset * light;
  v = clamp((log2(max(v, vec3f(1e-10))) + 12.47393) / 16.5, vec3f(0.0), vec3f(1.0));
  let v2 = v * v;
  let v4 = v2 * v2;
  v = 15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v + 0.4298 * v2 + 0.1191 * v - 0.00232;
  // A steeper, richer look than AgX's flat default.
  v = pow(max(v, vec3f(0.0)), vec3f(1.55));
  let grey = dot(v, vec3f(0.2126, 0.7152, 0.0722));
  v = mix(vec3f(grey), v, 1.62);
  return pow(max(outset * v, vec3f(0.0)), vec3f(2.2));
}

// Interleaved gradient noise, from 0 to 1.
fn grain(at: vec2f) -> f32 {
  return fract(52.9829189 * fract(dot(at, vec2f(0.06711056, 0.00583715))));
}

// Graded linear light with grain that changes 24 times a second. Write it
// to an sRGB target.
fn develop(light: vec3f, pixel: vec2f) -> vec3f {
  var graded = film_agx(light);
  let noise = grain(pixel + 5.588 * modulo(floor(rig.time * 24.0), 64.0)) - 0.5;
  graded += noise * (0.0025 + 0.02 * sqrt(graded) * (1.0 - graded));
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
