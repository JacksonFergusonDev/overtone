import * as THREE from "three";
import { WAVEFORM_SAMPLES } from "./frame";
import { FRACTAL_LOOKS, FractalMotion } from "./fractalMotion";
import { filmGrade } from "./hdrShaders";
import { disposeWorld, type HdrStage } from "./hdrStage";
import { HAT_SLOTS, KICK_SLOTS, SNARE_SLOTS } from "./hitHistory";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";

/**
 * Inspired by the shader art of Kishimisu (https://www.shadertoy.com/user/kishimisu),
 * whose folding rings the first look follows. The other seven fold different shapes.
 */

export const KISHIMISU_LOOKS = FRACTAL_LOOKS.length;

const common = /* glsl */ `
  precision highp float;
  uniform vec2 uResolution;
  uniform float uTime;
  uniform float uPhase;
  uniform float uRotation;
  uniform float uScale;
  uniform vec3 uRound;
  uniform vec3 uAngular;
  uniform vec3 uTurn;
  uniform float uTiling;
  uniform float uFalloff;
  uniform float uFold;
  uniform float uSpiral;
  uniform float uFrequency;
  uniform vec3 uBase;
  uniform vec3 uAccent;
  uniform vec4 uRipples[${KICK_SLOTS}];
  uniform sampler2D uKickShapes;
  uniform vec3 uFlares[${SNARE_SLOTS}];
  uniform vec2 uGlints[${HAT_SLOTS}];
  uniform vec2 uRing;
  uniform vec3 uDrop;
  uniform float uSwell;
  uniform float uTension;
  uniform float uDrain;
  uniform float uGlow;

  const float PI = 3.14159265359;
  const float TAU = 6.28318530718;
`;

/** The rings, in linear HDR light. */
const ringsFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;

  mat2 rot2(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
  }

  float hash(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
  }

  // Distance primitives for the eight folds.
  float sdHex(vec2 p) {
    p = abs(p);
    return max(p.x * 0.8660254 + p.y * 0.5, p.y);
  }

  float sdDiamond(vec2 p) {
    p = abs(p);
    return (p.x + p.y) * 0.70710678;
  }

  float sdRoundBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
  }

  float sdTriangle(vec2 p) {
    const float k = 1.7320508; // sqrt(3)
    p.x = abs(p.x) - 0.35;
    p.y = p.y + 0.35 / k;
    if (p.x + k * p.y > 0.0) {
      p = vec2(p.x - k * p.y, -k * p.x - p.y) * 0.5;
    }
    p.x -= clamp(p.x, -0.7, 0.0);
    return -length(p) * sign(p.y);
  }

  // The angle a mirrored into one sector of a kaleidoscope.
  float foldAngle(float a, float sectors) {
    float sector = TAU / sectors;
    return abs(mod(a + sector * 0.5, sector) - sector * 0.5);
  }

  void main() {
    float side = min(uResolution.x, uResolution.y);
    vec2 screen = (vUv - 0.5) * 2.0 * uResolution / side;
    float r = length(screen);
    float around = atan(screen.y, screen.x);
    vec2 uv = rot2(uRotation) * screen / uScale;
    float r0 = length(uv);

    // Kicks: each ripple pushes the rings outward where it passes, shaped
    // around the circle by the kick's own waveform.
    float push = 0.0;
    float side01 = abs(mod(around + PI, TAU) - PI) / PI;
    for (int i = 0; i < ${KICK_SLOTS}; ++i) {
      vec4 ripple = uRipples[i];
      if (ripple.y < 0.004) continue;
      vec2 spot = vec2(0.012 + side01 * 0.976, (ripple.w + 0.5) / ${KICK_SLOTS.toFixed(1)});
      float shape = textureLod(uKickShapes, spot, 0.0).r * 2.0 - 1.0;
      float x = (r - ripple.x - shape * 0.035 * ripple.z) / 0.075;
      push += exp(-x * x) * ripple.y;
    }

    // Kishimisu's folds, with every look's shape parameters blended, so a
    // change of look bends one pattern into the next.
    vec2 q = uv;
    if (uFold > 0.001) {
      // Folding the angle part of the way keeps every ring's radius, so a
      // morph bends the rings around instead of squashing them.
      float a = atan(q.y, q.x);
      a = mix(a, foldAngle(a, 6.0), uFold);
      q = length(q) * vec2(cos(a), sin(a));
    }
    if (uSpiral > 0.001) {
      // Unrolls the plane into Kishimisu's log-polar spiral through the
      // maps (z^k - 1) / k + k, which run from z itself (k = 1) to log z
      // (k = 0) and keep every small shape's proportions on the way.
      float k = 1.0 - uSpiral;
      float radius = max(length(q), 0.035);
      float a = atan(q.y, q.x);
      vec2 w = k > 0.001
        ? (pow(radius, k) * vec2(cos(k * a), sin(k * a)) - vec2(1.0, 0.0)) / k + vec2(k, 0.0)
        : vec2(log(radius), a);
      q = w * mix(vec2(1.0), vec2(0.58, 1.5 / PI), uSpiral) - vec2(uPhase * 0.06 * uSpiral, 0.0);
    }

    vec3 light = vec3(0.0);
    float lit = 0.0;
    vec3 tint = uBase;
    for (int i = 0; i < 4; i++) {
      float fi = float(i);
      float alternate = mod(fi, 2.0) < 0.5 ? 1.0 : -1.0;
      q = rot2((uTurn.x + uTurn.y * fi) * mix(1.0, alternate, uTurn.z)) * q;
      q = fract(q * uTiling) - 0.5;
      // Only the shapes this look (or the morph) uses are worked out.
      float d = 0.0;
      if (uRound.x > 0.0) d += uRound.x * length(q);
      if (uRound.y > 0.0) d += uRound.y * sdHex(q);
      if (uRound.z > 0.0) d += uRound.z * sdDiamond(q);
      if (uAngular.x > 0.0) d += uAngular.x * abs(sdRoundBox(q, vec2(0.24), 0.06));
      if (uAngular.y > 0.0) d += uAngular.y * abs(sdTriangle(q));
      if (uAngular.z > 0.0) d += uAngular.z * min(abs(q.x), abs(q.y));
      d *= exp(-r0 * uFalloff);

      float wave = d * uFrequency - uPhase - push * 1.4 + fi * 0.34;
      // Distance to the middle of the nearest ring.
      float s = sin(wave) / uFrequency;
      float pixel = fwidth(d);
      float period = TAU / uFrequency;
      // Deeper layers are thinner and dimmer, like rings further from focus;
      // the bass thickens the inner ones while it holds.
      float width = (0.0032 + fi * 0.0014) * (1.0 + uSwell * 1.3 * exp(-r * 2.2));
      float w = max(width, pixel * 0.8);
      float core = exp(-s * s / (w * w)) * width / w;
      float halo = 0.012 / (1.0 + s * s / (w * w * 16.0));
      // Where rings crowd closer than a few pixels, only their average is
      // left, so they never shimmer or form moire.
      float resolved = smoothstep(2.5, 6.0, period / max(pixel, 1e-6));
      // Kept dim, so crowded rings read as haze rather than a flat fill.
      float average = 0.4 * (width * 1.77 + 0.012 * w * 12.6) / period;
      float ring = mix(average, core + halo, resolved);

      float depth = mix(1.0, 0.3, fi / 3.0);
      vec3 layerTint = mix(uBase, uAccent, clamp(fi / 3.0 * 0.75 + r * 0.2, 0.0, 1.0));
      light += layerTint * ring * depth;
      lit += core * resolved * depth;
      if (i == 0) tint = layerTint;
    }
    // Brightest in the middle, falling away toward the edges.
    float centre = 0.05 + 1.9 * exp(-r * r * 1.6);
    light *= centre * 2.2;
    lit *= centre;

    vec3 pale = mix(uAccent, vec3(1.0), 0.55);
    // Kicks light the rings they push.
    light += pale * lit * min(push, 1.5) * 6.0;

    // Hats: glints on the outer rings only.
    float outer = smoothstep(0.6, 1.05, r);
    float sector = floor(around / TAU * 72.0);
    for (int i = 0; i < ${HAT_SLOTS}; ++i) {
      vec2 glint = uGlints[i];
      if (glint.y <= 0.0) continue;
      light += pale * lit * outer * step(0.86, hash(vec2(sector, glint.x))) * glint.y * 9.0;
    }

    // Claps: a flare runs outward along one sector.
    for (int i = 0; i < ${SNARE_SLOTS}; ++i) {
      vec3 flare = uFlares[i];
      if (flare.z < 0.003) continue;
      float off = abs(mod(around - flare.x + PI, TAU) - PI);
      float x = (r - 0.15 - flare.y * 0.95) / 0.2;
      float local = exp(-off * off / 0.06 - x * x);
      light += mix(uAccent, pale, 0.5) * lit * local * flare.z * 8.0;
    }

    // Downbeats: a ring of light closes in from the edge.
    float closing = 1.5 - uRing.x * 1.9;
    float x = (r - closing) / 0.05;
    light += tint * lit * exp(-x * x) * uRing.y * step(0.05, closing) * 5.0;

    // The drop's shell flies out from the middle.
    float shell = uDrop.x * 1.3;
    x = (r - shell) / 0.09;
    light += pale * (lit * 5.0 + 0.05) * exp(-x * x) * uDrop.y * exp(-uDrop.x * 0.9);

    // A build drains the light from the edges inward.
    light *= 1.0 - uDrain * 0.85 * smoothstep(0.15, 0.9, r);
    light *= uGlow;
    // A faint pool of the look's color behind the middle; otherwise black.
    light += uBase * 0.0025 * exp(-r * r * 1.5);
    gl_FragColor = vec4(light, 1.0);
  }
`;

/** Grades the HDR picture for the screen. */
const gradeFragment = /* glsl */ `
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

/**
 * Draws Fractal: Kishimisu's folding rings in HDR with bloom and the shared
 * film grade. `FractalMotion` decides what moves and when.
 */
export class KishimisuFractalScene {
  /** Draws the finished picture; add it to the main scene. */
  readonly mesh: THREE.Mesh;
  readonly motion = new FractalMotion();
  private readonly world = new THREE.Scene();
  private readonly kickShapes = new THREE.DataTexture(
    this.motion.hits.bytes,
    WAVEFORM_SAMPLES,
    KICK_SLOTS,
    THREE.RedFormat,
  );
  private readonly own = {
    uPhase: { value: 0 },
    uRotation: { value: 0 },
    uScale: { value: 1 },
    uRound: { value: this.motion.shape.round },
    uAngular: { value: this.motion.shape.angular },
    uTurn: { value: this.motion.shape.turn },
    uTiling: { value: 1.5 },
    uFalloff: { value: 1 },
    uFold: { value: 0 },
    uSpiral: { value: 0 },
    uFrequency: { value: 8 },
    uBase: { value: this.motion.shape.base },
    uAccent: { value: this.motion.shape.accent },
    uRipples: { value: this.motion.ripples },
    uKickShapes: { value: this.kickShapes },
    uFlares: { value: this.motion.flares },
    uGlints: { value: this.motion.hits.glints },
    uRing: { value: this.motion.ring },
    uDrop: { value: this.motion.drop },
    uSwell: { value: 0 },
    uTension: { value: 0 },
    uDrain: { value: 0 },
    uGlow: { value: 0 },
  };

  constructor(
    private readonly stage: HdrStage,
    shared: Record<string, THREE.IUniform>,
  ) {
    this.kickShapes.minFilter = this.kickShapes.magFilter = THREE.LinearFilter;
    this.kickShapes.needsUpdate = true;
    const uniforms = { ...shared, ...this.own };
    this.world.add(stage.quad(stage.material(ringsFragment, uniforms)));
    this.mesh = stage.quad(
      stage.material(gradeFragment, {
        ...uniforms,
        uPicture: { value: stage.picture.texture },
        uBloom: { value: stage.bloom },
      }),
    );
  }

  precompile(): void {
    this.stage.precompile(this.world);
  }

  reset(): void {
    this.motion.reset();
  }

  /** `look` is the look to show, or to move toward. */
  update(
    dt: number,
    events: MusicEvents,
    levels: AudioLevels,
    waveform: Float32Array,
    look: number,
  ): void {
    const { motion, own } = this;
    if (motion.update(dt, events, levels, waveform, look)) {
      this.kickShapes.needsUpdate = true;
    }
    const { shape } = motion;
    own.uPhase.value = motion.phase;
    own.uRotation.value = motion.angle;
    own.uScale.value = motion.scale;
    own.uTiling.value = shape.tiling;
    own.uFalloff.value = shape.falloff;
    own.uFold.value = shape.fold;
    own.uSpiral.value = shape.spiral;
    own.uFrequency.value = shape.frequency;
    own.uSwell.value = motion.swell;
    own.uTension.value = events.tension;
    own.uDrain.value = motion.drain;
    own.uGlow.value = motion.glow;
    this.stage.render(this.world);
  }

  dispose(): void {
    this.mesh.removeFromParent();
    (this.mesh.material as THREE.ShaderMaterial).dispose();
    disposeWorld(this.world, this.stage);
    this.kickShapes.dispose();
  }
}
