/** Shader pieces shared by the scenes drawn through `HdrStage`. */

/** Random helpers for placing particles from their seeds. */
export const scatter = /* glsl */ `
  float hash1(float n) {
    return fract(sin(n) * 43758.5453);
  }
  vec3 onSphere(float a, float b) {
    float z = a * 2.0 - 1.0;
    return vec3(sqrt(max(0.0, 1.0 - z * z)) * vec2(cos(b * TAU), sin(b * TAU)), z);
  }
  // A bell curve from two uniform numbers.
  float bell(float a, float b) {
    return sqrt(-2.0 * log(max(a, 1e-4))) * cos(b * TAU);
  }
`;

/** A particle: a soft dot in focus, widening to an even disc out of focus. */
export const pointFragment = /* glsl */ `
  precision highp float;
  varying vec3 vLight;
  varying float vBokeh;

  void main() {
    float r = length(gl_PointCoord - 0.5) * 2.0;
    float soft = exp(-r * r * 3.2) * 1.9 * smoothstep(1.0, 0.8, r);
    float disc = smoothstep(1.0, 0.86, r) * (0.75 + 0.25 * r * r);
    gl_FragColor = vec4(vLight * mix(soft, disc, vBokeh), 1.0);
  }
`;

/**
 * Bloom, first half: each level averages a 13-tap neighborhood of the one
 * above it. The first weighs taps down by their brightness so that a single
 * hot particle does not flicker.
 */
export const bloomDownFragment = /* glsl */ `
  precision highp float;
  varying vec2 vUv;
  uniform sampler2D uSource;
  uniform vec2 uTexel;
  uniform float uFirst;

  vec3 tap(float x, float y) {
    return textureLod(uSource, vUv + vec2(x, y) * uTexel, 0.0).rgb;
  }
  vec4 box(vec3 a, vec3 b, vec3 c, vec3 d, float share) {
    vec3 mean = (a + b + c + d) * 0.25;
    float weight = share * mix(1.0, 1.0 / (1.0 + max(max(mean.r, mean.g), mean.b)), uFirst);
    return vec4(mean * weight, weight);
  }

  void main() {
    vec3 a = tap(-2.0, 2.0), b = tap(0.0, 2.0), c = tap(2.0, 2.0);
    vec3 d = tap(-2.0, 0.0), e = tap(0.0, 0.0), f = tap(2.0, 0.0);
    vec3 g = tap(-2.0, -2.0), h = tap(0.0, -2.0), i = tap(2.0, -2.0);
    vec3 j = tap(-1.0, 1.0), k = tap(1.0, 1.0), l = tap(-1.0, -1.0), m = tap(1.0, -1.0);
    vec4 sum = box(j, k, l, m, 0.5) + box(a, b, d, e, 0.125) + box(b, c, e, f, 0.125)
      + box(d, e, g, h, 0.125) + box(e, f, h, i, 0.125);
    gl_FragColor = vec4(sum.rgb / sum.w, 1.0);
  }
`;

/** Bloom, second half: widens the level below and adds it to this one. */
export const bloomUpFragment = /* glsl */ `
  precision highp float;
  varying vec2 vUv;
  uniform sampler2D uSource;
  uniform sampler2D uWider;
  uniform vec2 uTexel;
  uniform vec2 uShares;

  vec3 tap(float x, float y) {
    return textureLod(uWider, vUv + vec2(x, y) * uTexel, 0.0).rgb;
  }

  void main() {
    vec3 wider = tap(0.0, 0.0) * 4.0
      + (tap(-1.0, 0.0) + tap(1.0, 0.0) + tap(0.0, -1.0) + tap(0.0, 1.0)) * 2.0
      + tap(-1.0, -1.0) + tap(1.0, -1.0) + tap(-1.0, 1.0) + tap(1.0, 1.0);
    vec3 here = textureLod(uSource, vUv, 0.0).rgb;
    gl_FragColor = vec4(here * uShares.x + wider / 16.0 * uShares.y, 1.0);
  }
`;

/** Turns linear HDR light into the final picture, with film color and grain. */
export const filmGrade = /* glsl */ `
  // AgX by Troy Sobotka, in Benjamin Wrensch's polynomial fit (MIT). Bright
  // colors lose saturation the way film does instead of clipping to neon.
  vec3 agx(vec3 v) {
    const mat3 inset = mat3(
      0.842479062253094, 0.0423282422610123, 0.0423756549057051,
      0.0784335999999992, 0.878468636469772, 0.0784336,
      0.0792237451477643, 0.0791661274605434, 0.879142973793104);
    const mat3 outset = mat3(
      1.19687900512017, -0.0528968517574562, -0.0529716355144438,
      -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
      -0.0990297440797205, -0.0989611768448433, 1.15107367264116);
    v = inset * v;
    v = clamp((log2(max(v, vec3(1e-10))) + 12.47393) / 16.5, 0.0, 1.0);
    vec3 v2 = v * v;
    vec3 v4 = v2 * v2;
    v = 15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v + 0.4298 * v2 + 0.1191 * v - 0.00232;
    // A steeper, richer look than AgX's flat default.
    v = pow(max(v, 0.0), vec3(1.55));
    float grey = dot(v, vec3(0.2126, 0.7152, 0.0722));
    v = mix(vec3(grey), v, 1.62);
    return pow(max(outset * v, 0.0), vec3(2.2));
  }

  float grain(vec2 at) {
    return fract(52.9829189 * fract(dot(at, vec2(0.06711056, 0.00583715))));
  }

  vec3 develop(vec3 light, vec2 pixel, float time) {
    vec3 graded = agx(light);
    float noise = grain(pixel + 5.588 * mod(floor(time * 24.0), 64.0)) - 0.5;
    graded += noise * (0.0025 + 0.02 * sqrt(graded) * (1.0 - graded));
    return max(graded, 0.0);
  }
`;
