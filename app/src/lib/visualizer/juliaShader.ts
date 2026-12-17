import { filmGrade } from "./hdrShaders";
import { SERIES_REACH, SERIES_TERMS } from "./juliaMotion";
import { HAT_SLOTS, KICK_SLOTS, SNARE_SLOTS } from "./hitHistory";

/**
 * Julia's shaders. Every pixel follows its orbit under z -> z^2 + c until it
 * escapes (outside the thread) or settles onto the attracting fixed point,
 * the heart (inside). Outside, the distance estimate draws the thread as a
 * line of constant width at any depth of detail. Inside, Koenigs' coordinate
 * gives each point a depth: deep near a heart, rising toward the thread.
 */
const common = /* glsl */ `
  precision highp float;
  uniform vec2 uResolution;
  uniform float uTime;
  uniform vec2 uC;
  uniform vec2 uMu;
  uniform vec2 uSeries[${SERIES_TERMS}];
  uniform float uMiddle;
  uniform float uSpan;
  uniform float uRotation;
  uniform float uSpin;
  uniform vec3 uDeep;
  uniform vec3 uHot;
  uniform vec3 uPale;
  uniform sampler2D uKickShapes;
  uniform vec4 uWaves[${KICK_SLOTS}];
  uniform vec4 uFlares[${SNARE_SLOTS}];
  uniform vec2 uGlints[${HAT_SLOTS}];
  uniform vec2 uRing;
  uniform vec3 uDrop;
  uniform float uSwell;
  uniform float uBassPhase;
  uniform float uTension;
  uniform float uDrain;
  uniform float uGlow;

  const float TAU = 6.2831853;
  const float PI = 3.14159265;

  vec2 cmul(vec2 a, vec2 b) {
    return vec2(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
  }
  float hash(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
  }

  // A point of the screen, with the short side from -0.5 to 0.5, on the
  // julia's plane.
  vec2 plane(vec2 p, float span, float turn) {
    float c = cos(turn);
    float s = sin(turn);
    return mat2(c, s, -s, c) * p * span;
  }

  // Follows z0's orbit. kind is 1 once it escapes, -1 once it settles on the
  // heart, and 0 when it is still on the thread after every step.
  void orbit(vec2 z0, int steps, out float kind, out float n, out vec2 z, out vec2 dz) {
    vec2 heart = 0.5 * uMu;
    z = z0;
    dz = vec2(1.0, 0.0);
    kind = 0.0;
    n = 0.0;
    for (int i = 0; i < 200; ++i) {
      if (i >= steps) break;
      float m = dot(z, z);
      if (m > 4096.0) { kind = 1.0; break; }
      vec2 w = z - heart;
      if (dot(w, w) < ${(SERIES_REACH * SERIES_REACH).toFixed(4)}) { kind = -1.0; break; }
      // Orbits this unstable lie closer to the thread than any pixel.
      if (dot(dz, dz) > 1e30) break;
      dz = 2.0 * cmul(z, dz);
      z = cmul(z, z) + uC;
      n += 1.0;
    }
  }

  // Koenigs' map near the heart, from its series.
  vec2 koenigs(vec2 w) {
    vec2 sum = uSeries[${SERIES_TERMS - 1}];
    for (int i = ${SERIES_TERMS - 2}; i >= 0; --i) sum = cmul(sum, w) + uSeries[i];
    return w + cmul(cmul(sum, w), w);
  }

  // Distance from an escaping point to the thread, in julia units.
  float outside(vec2 z, vec2 dz) {
    float m = length(z);
    return 0.5 * m * log(m) / max(length(dz), 1e-20);
  }
`;

/**
 * The thread, its corona, and the gas inside it, in HDR, plus the far echo
 * drawn by `juliaEchoFragment`.
 */
export const juliaBodyFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;
  uniform sampler2D uEcho;

  // A band of light at 'at' along a coordinate, kept at least a pixel or so
  // wide where the coordinate changes fast, with the same total light.
  float band(float x, float at, float width, float pixel) {
    float wide = max(width, pixel * 1.5);
    float d = (x - at) / wide;
    return exp(-d * d) * width / wide;
  }

  void main() {
    float side = min(uResolution.x, uResolution.y);
    vec2 p = (vUv - 0.5) * uResolution / side;
    float r = length(p);
    vec2 z0 = plane(p, uSpan, uRotation);
    float unit = uSpan / side;

    float kind, n;
    vec2 z, dz;
    orbit(z0, 160, kind, n, z, dz);

    // Sharp in the middle, softer toward the edges, like a lens focused on
    // the heart of the picture.
    float focus = 1.0 + 2.4 * smoothstep(0.2, 0.75, r);
    float width = unit * (1.15 + uSwell * 0.6) * focus;
    // A build takes the light from the outside in.
    float rim = 1.0 - uDrain * (0.55 + 0.4 * smoothstep(0.05, 0.5, r));
    float reignite = uDrop.y * exp(-uDrop.x * 1.1) * smoothstep(0.0, 0.08, uDrop.x);

    float d = 0.0;
    float sigma = 9.0;
    float around = 0.0;
    if (kind > 0.5) {
      d = outside(z, dz);
    } else if (kind < -0.5) {
      vec2 w = z - 0.5 * uMu;
      // Koenigs' map, so depth doesn't step between orbits that took one
      // more turn to settle.
      vec2 g = koenigs(w);
      float k = -log(length(uMu));
      // Measured from the body's widest place, since shapes near a pinch
      // run deep everywhere.
      sigma = n * k + log(max(length(g), 1e-30)) - uMiddle;
      around = atan(g.y, g.x) - n * atan(uMu.y, uMu.x);
      // Depth rises like a power of the distance to the thread; its rate is
      // how much faster the orbit spread than it settled.
      float spread = log(max(length(dz), 1e-30));
      d = (n * k / max(spread, 1.0)) * length(w) / max(length(dz), 1e-30);
      d = max(d, width * 0.3);
      // That only holds for orbits that ran along the thread before they
      // settled, not for those that fell straight into a heart.
      float gate = smoothstep(1.5, 4.0, spread);
      d = gate > 0.001 ? d / gate : 1e6;
    }

    // The downbeat ring closes in from outside and lights the thread as it
    // arrives.
    float ringAt = log(0.35) - uRing.x * 3.0;
    float arrive = uRing.y * exp(-pow((ringAt - log(0.006)) * 0.9, 2.0));

    float x = d / width;
    float core = exp(-x * x);
    float halo = 1.0 / (1.0 + x * x * 0.06);
    float thread = (core * 2.2 + halo * 0.012) / focus;
    vec3 light = mix(uHot, uPale, 0.25 + 0.45 * core) * thread * uGlow * rim
      * (1.0 + uSwell * 0.7 + reignite * 1.8 + arrive * 0.9);

    // Hats: glints along the thread.
    vec2 cell = floor(z0 * 26.0);
    for (int i = 0; i < ${HAT_SLOTS}; ++i) {
      vec2 glint = uGlints[i];
      if (glint.y <= 0.0) continue;
      light += uPale * core * step(0.94, hash(cell + glint.x)) * glint.y * 7.0;
    }

    // Claps: a flare bursts off one spot on the thread and spreads outward.
    for (int i = 0; i < ${SNARE_SLOTS}; ++i) {
      vec4 flare = uFlares[i];
      if (flare.w < 0.003) continue;
      float reach = 0.035 + flare.z * 0.26;
      vec2 off = z0 - flare.xy;
      float local = exp(-dot(off, off) / (reach * reach));
      float plume = exp(-d / (0.003 + flare.z * 0.05));
      light += mix(uPale, uHot, min(flare.z * 1.6, 0.8)) * flare.w * local
        * (core * 5.0 + plume * (kind > 0.5 ? 1.4 : 0.5));
    }

    if (kind > 0.5) {
      // The corona: a haze around the thread that falls off into the dark.
      float lr = log(max(d, 1e-7));
      float pixel = fwidth(lr);
      float near = 0.03 + uSwell * 0.02;
      float corona = exp(-d / near) * 0.1 + exp(-d / 0.18) * 0.015;
      // Bass ripples run out through it at the note's pitch.
      float fine = 1.0 - smoothstep(0.12, 0.3, pixel);
      corona *= 1.0 + uSwell * 0.85 * sin(lr * 7.0 - uBassPhase) * fine;
      light += mix(uDeep, uHot, 0.35) * corona * uGlow * rim;

      light += mix(uHot, uPale, 0.5) * band(lr, ringAt, 0.1, pixel) * uRing.y
        * smoothstep(log(0.004), log(0.03), ringAt) * exp(-d * 4.0) * 0.35;

      // The drop's shell flies out from the thread.
      float shellAt = log(0.003) + uDrop.x * 2.4;
      light += uPale * band(lr, shellAt, 0.3, pixel) * uDrop.y
        * exp(-uDrop.x * 1.8) * smoothstep(0.0, 0.05, uDrop.x) * exp(-d * 2.5) * 1.6;
    } else if (kind < -0.5) {
      float pixel = fwidth(sigma);
      // Gas fills the body, thickest in the folds near the thread.
      float fold = smoothstep(-0.9, 2.3, sigma);
      // Its grain follows Koenigs' coordinates: rings of equal depth and
      // spokes out of each heart. Where they are finer than a pixel, only
      // their average is left.
      float fine = 1.0 - smoothstep(0.2, 0.5, max(pixel * 0.9, fwidth(around) * 6.0 / TAU));
      float grid = 0.5 + 0.5 * cos(around * 6.0 + uSpin * 3.0) * cos(sigma * TAU * 0.9 - uSpin);
      float gas = (0.03 + 0.4 * fold * fold) * (1.0 + 0.9 * (grid - 0.5) * fine);
      light += mix(uDeep, uHot, fold * 0.5) * gas * uGlow * rim * (1.0 + reignite);

      // Kicks: a wave from each heart out into the folds, shaped by its sound.
      float side01 = abs(mod(around + PI, TAU) - PI) / PI;
      for (int i = 0; i < ${KICK_SLOTS}; ++i) {
        vec4 wave = uWaves[i];
        if (wave.y < 0.004) continue;
        vec2 spot = vec2(0.012 + side01 * 0.976, (wave.w + 0.5) / ${KICK_SLOTS.toFixed(1)});
        float shape = textureLod(uKickShapes, spot, 0.0).r * 2.0 - 1.0;
        float front = band(sigma, wave.x + shape * 0.14 * wave.z, 0.12, pixel);
        light += mix(uHot, uPale, 0.3 + wave.z * 0.5) * front * wave.y
          * (0.12 + 0.3 * fold) * (0.5 + uGlow);
      }

      // A build draws the light into every chamber's heart.
      float heart = smoothstep(0.1, -2.3, sigma);
      light += mix(uHot, uPale, heart * 0.6) * heart * (uDrain * 2.6 + uTension * 0.4);
    }

    light += textureLod(uEcho, vUv, 0.0).rgb * (1.0 + uRing.y * 0.8) * rim;
    gl_FragColor = vec4(light, 1.0);
  }
`;

/**
 * The far echo: a larger copy of the thread just in front of the camera, so
 * far out of focus that it is only a soft fringe at the edges of the frame.
 * It is drawn small and blurred by its low resolution.
 */
export const juliaEchoFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;

  void main() {
    float side = min(uResolution.x, uResolution.y);
    vec2 p = (vUv - 0.5) * uResolution / side;
    float r = length(p);
    vec2 z0 = plane(p, uSpan * 0.42, -uRotation * 0.6 + 0.9);
    float kind, n;
    vec2 z, dz;
    orbit(z0, 96, kind, n, z, dz);
    // Only its thread shows; the body behind it stays dark.
    float d = kind > 0.5 ? outside(z, dz) : (kind < -0.5 ? 1.0 : 0.0);
    float glow = exp(-d / 0.05);
    // Kept out of the middle, where the subject is.
    float edge = smoothstep(0.3, 0.85, r);
    vec3 light = mix(uDeep, uHot, 0.4) * glow * edge * uGlow * 0.025;
    gl_FragColor = vec4(light, 1.0);
  }
`;

/** Specks of dust drifting close to the camera, far out of focus. */
export const juliaDustVertex = /* glsl */ `
  ${common}
  attribute vec4 seed;
  varying vec3 vLight;
  varying float vBokeh;

  void main() {
    float side = min(uResolution.x, uResolution.y);
    vec2 drift = vec2(0.0042, 0.0026) * (0.4 + seed.w) * uTime;
    vec2 at = fract(seed.xy + drift) - 0.5;
    // Wrapping around the frame would pop, so specks fade out at its edge.
    float fade = smoothstep(0.5, 0.42, abs(at.x)) * smoothstep(0.5, 0.42, abs(at.y));
    float near = seed.z;
    float drawn = (6.0 + near * 34.0) * side / 1080.0;
    float level = (0.0025 + 0.004 * seed.w) * uGlow * fade * (1.0 - uDrain * 0.6);
    vLight = mix(uDeep, uPale, 0.3 + 0.4 * seed.w) * level;
    vBokeh = 1.0;
    gl_PointSize = drawn;
    gl_Position = vec4(at * 2.0, 0.0, 1.0);
  }
`;

/** Grades the HDR picture for the screen. */
export const juliaGradeFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;
  uniform sampler2D uPicture;
  uniform sampler2D uBloom;
  ${filmGrade}

  void main() {
    float side = min(uResolution.x, uResolution.y);
    vec2 c = (vUv - 0.5) * uResolution / side;
    float r = length(c);
    vec2 outward = c / max(r, 1e-4) * side / uResolution;
    // Lenses split color a little toward the edge.
    vec2 split = outward * r * r * 0.0016;
    vec3 light = vec3(
      textureLod(uPicture, vUv - split, 0.0).r,
      textureLod(uPicture, vUv, 0.0).g,
      textureLod(uPicture, vUv + split, 0.0).b);
    light += textureLod(uBloom, vUv, 0.0).rgb;
    light *= 1.0 - uTension * 0.4 * smoothstep(0.25, 0.9, r);
    light *= 1.0 - 0.45 * smoothstep(0.35, 1.15, r);
    gl_FragColor = vec4(develop(light * 1.4, gl_FragCoord.xy, uTime), 1.0);
    #include <colorspace_fragment>
  }
`;
