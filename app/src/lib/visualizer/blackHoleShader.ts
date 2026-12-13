import { filmGrade, scatter } from "./hdrShaders";
import { HAT_SLOTS, KICK_SLOTS, SNARE_SLOTS } from "./hitHistory";
import {
  CAMERA_DISTANCE,
  CAPTURED_SHARE,
  CRITICAL_B,
  IMAGE_ANGLES,
  IMAGE_DEPTHS,
  MAX_B,
  RAY_ANGLE,
  RAY_ROWS,
  RAY_STEPS,
} from "./lightPaths";
import {
  GAS_CYCLE,
  RING_CELLS,
  RING_SPAN,
  RING_START,
} from "./blackHoleMotion";

/**
 * Black Hole's shaders. The hole sits at the origin of view space (x right,
 * y up, z toward the viewer) and its horizon has radius 2. Both the gas, drawn
 * per pixel, and the particles look up their bent light paths in the tables
 * from `lightPaths.ts`, so nothing marches a ray.
 */
const common = /* glsl */ `
  precision highp float;
  precision highp sampler3D;
  uniform vec2 uResolution;
  uniform float uTime;
  uniform vec3 uVariants;
  uniform float uMids;
  uniform float uVocal;
  uniform sampler2D uSpectrum;
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform sampler3D uNoise;
  uniform sampler2D uRays;
  uniform sampler2D uImages;
  uniform sampler2D uKickShapes;
  uniform vec4 uWaves[${KICK_SLOTS}];
  uniform vec3 uFlares[${SNARE_SLOTS}];
  uniform vec2 uGlints[${HAT_SLOTS}];
  uniform vec3 uDrop;
  uniform vec3 uAxis;
  uniform float uFlow;
  uniform float uInfall;
  uniform float uZoom;
  uniform float uDrive;
  uniform float uTension;
  uniform float uDrain;
  uniform float uSwell;
  uniform sampler2D uRings;
  uniform float uJet;
  uniform float uJetAge;

  const float TAU = 6.2831853;
  const float CAMERA = ${CAMERA_DISTANCE.toFixed(1)};
  const float CRITICAL = ${CRITICAL_B.toFixed(6)};
  const float MAX_B = ${MAX_B.toFixed(6)};
  // Short sides of the window per unit of tangent.
  const float LENS = 0.84;
  const float INNER = 5.4;
  const float OUTER = 23.0;

  vec3 byLook(vec3 a, vec3 b, vec3 c) {
    return a * uVariants.x + b * uVariants.y + c * uVariants.z;
  }
  // Each look runs from a deep tone through a hot one to near white.
  vec3 deepTone() {
    return mix(byLook(vec3(0.95, 0.16, 0.03), vec3(0.06, 0.20, 1.0), vec3(0.20, 0.10, 1.0)), uPrimary, 0.06);
  }
  vec3 hotTone() {
    return byLook(vec3(1.0, 0.50, 0.17), vec3(0.28, 0.58, 1.0), vec3(0.66, 0.36, 1.0));
  }
  vec3 paleTone() {
    return byLook(vec3(1.0, 0.86, 0.68), vec3(0.80, 0.91, 1.0), vec3(1.0, 0.88, 0.90));
  }
  // The color of gas from cold (0) to white-hot (1).
  vec3 glow(float heat) {
    vec3 tint = mix(deepTone(), hotTone(), smoothstep(0.10, 0.55, heat));
    return mix(tint, paleTone(), smoothstep(0.50, 1.15, heat));
  }

  float spectrum(float band) {
    return textureLod(uSpectrum, vec2(band, 0.5), 0.0).r;
  }
  float noise3(vec3 p) {
    return textureLod(uNoise, p, 0.0).r;
  }
  // Orbits are quicker close in, as Kepler has it.
  float orbitRate(float r) {
    return pow(INNER / r, 1.5);
  }
  // Two directions spanning the disk.
  void diskBasis(out vec3 a, out vec3 b) {
    a = normalize(cross(uAxis, vec3(0.0, 0.0, 1.0)));
    b = cross(uAxis, a);
  }
  // The drop lights the disk again from the inside out.
  float dropFront() {
    return 4.0 + 46.0 * (1.0 - exp(-uDrop.x * 1.5));
  }
  float dropFade() {
    return uDrop.y * exp(-uDrop.x * 1.7);
  }

  // Bass passing a point on its way out: its level, then its ripple.
  vec2 bassAt(float r) {
    float cell = clamp((r - ${RING_START.toFixed(1)}) / ${RING_SPAN.toFixed(1)}, 0.0, 1.0);
    return textureLod(uRings, vec2((cell * ${(RING_CELLS - 1).toFixed(1)} + 0.5) / ${RING_CELLS.toFixed(1)}, 0.5), 0.0).rg;
  }

  // Height of the disk's middle at a point. Returns the brightness of each
  // kick's shock there, how young it is, and how thin it leaves the gas behind.
  vec3 shock(float r, float around, out float height) {
    vec3 crest = vec3(0.0);
    height = 0.0;
    float fold = abs(mod(around + 0.5 * TAU, TAU) - 0.5 * TAU) / (0.5 * TAU);
    for (int i = 0; i < ${KICK_SLOTS}; ++i) {
      vec4 wave = uWaves[i];
      float d = r - wave.x;
      if (wave.y < 0.004 || d > 4.5 || d < -8.0) continue;
      // Two samples either side round off the corners between stored points.
      vec2 spot = vec2(0.012 + fold * 0.976, (float(i) + 0.5) / ${KICK_SLOTS.toFixed(1)});
      float shape = textureLod(uKickShapes, spot - vec2(0.008, 0.0), 0.0).r
        + textureLod(uKickShapes, spot + vec2(0.008, 0.0), 0.0).r - 1.0;
      // Steep in front, with a wake behind. Any steeper and the front would
      // jump clear of itself between frames instead of gliding.
      d += shape * 0.30 * wave.z;
      float front = exp(-d * d * (d > 0.0 ? 3.5 : 1.4));
      float swell = exp(-d * d * (d > 0.0 ? 1.6 : 0.30));
      height += (0.35 + shape * 0.95) * swell * wave.y * wave.z * smoothstep(5.0, 9.0, r);
      crest += vec3(front, front * wave.w, exp(-pow((d + 3.2) * 0.50, 2.0)) + 0.6 * exp(-pow((d - 1.9) * 0.9, 2.0))) * smoothstep(0.0, 0.35, wave.y) * vec3(wave.y, wave.y, 1.0);
    }
    return crest;
  }
`;

/**
 * The gas and the hole. Each ray's plane cuts the disk's plane along a line
 * through the hole, so the ray crosses the disk at known angles: once in front
 * or behind, again after bending around the back, and a third time in the thin
 * ring at the shadow's edge. Around each crossing a few samples integrate the
 * gas through the disk's thickness.
 */
export const blackHoleGasFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;
  const int SLICES = 7;

  float rayAt(float row, float angle) {
    return textureLod(uRays, vec2(
      (angle / ${RAY_ANGLE.toFixed(6)} * ${(RAY_STEPS - 1).toFixed(1)} + 0.5) / ${RAY_STEPS.toFixed(1)},
      (row * ${(RAY_ROWS - 1).toFixed(1)} + 0.5) / ${RAY_ROWS.toFixed(1)}), 0.0).r;
  }
  float rowOf(float b) {
    const float SHARE = ${CAPTURED_SHARE.toFixed(4)};
    return b < CRITICAL
      ? SHARE * (1.0 - pow(1.0 - b / CRITICAL, 1.0 / 3.0))
      : SHARE + (1.0 - SHARE) * pow((b - CRITICAL) / (MAX_B - CRITICAL), 1.0 / 3.0);
  }

  // Streaks in the gas, sheared by its own orbit. Two copies of the pattern
  // take turns, each starting over before it winds too tight to draw.
  float streaks(float r, float around, float height) {
    float rate = orbitRate(r);
    float inward = log(r) * 1.15 + uInfall;
    // Shear only winds the pattern up. Unwinding it would look like the disk
    // was running backward, with every band sliding in toward the hole.
    float sum = 0.0;
    for (int i = 0; i < 2; ++i) {
      float turn = uFlow / ${GAS_CYCLE.toFixed(1)} + 0.5 * float(i);
      float phase = fract(turn);
      float spun = around - rate * phase * ${GAS_CYCLE.toFixed(1)} - uFlow * 0.18;
      vec2 ring = vec2(cos(spun), sin(spun));
      vec3 at = vec3(ring * 0.30, inward + height * 0.05 + floor(turn) * 0.37 + float(i) * 0.5);
      float gas = noise3(at) * 0.42 + noise3(vec3(ring * 0.55, inward * 3.3 + height * 0.11 + 0.3)) * 0.36
        + noise3(vec3(ring * 1.30, inward * 8.5 + height * 0.2 + 0.7)) * 0.22;
      sum += gas * (1.0 - abs(phase * 2.0 - 1.0));
    }
    return sum;
  }

  void main() {
    float side = min(uResolution.x, uResolution.y);
    vec2 at = (vUv - 0.5) * uResolution / side / (uZoom * LENS);
    float slope = max(length(at), 1e-5);
    float b = MAX_B * slope / sqrt(1.0 + slope * slope);
    float row = rowOf(b);
    vec3 away = vec3(at / slope, 0.0);
    vec3 a, c;
    diskBasis(a, c);

    vec3 light = vec3(0.0);
    float through = 1.0;
    float rise = uAxis.z;
    float lean = dot(away, uAxis);
    float steep = max(length(vec2(rise, lean)), 1e-3);
    float crossing = atan(lean < 0.0 ? rise : -rise, abs(lean) + 1e-6);
    if (crossing < 0.0) crossing += 0.5 * TAU;

    float reach = OUTER * (1.0 - uDrain * 0.52);
    for (int k = 0; k < 3; ++k) {
      float angle = crossing + float(k) * 0.5 * TAU;
      float u = rayAt(row, angle);
      if (u >= 0.5) break;
      float r0 = 1.0 / max(u, 1e-3);
      float thick0 = 0.055 * min(r0, OUTER) * (0.75 + bassAt(r0).x * 0.7);
      // Angle over which the ray is inside the gas; long for grazing rays.
      float span = min(2.6 * (thick0 + 0.5) / (min(r0, OUTER) * steep), 0.75);
      if (u < 1.0 / (OUTER + 9.0) && rayAt(row, max(angle - span, 0.0)) < 1.0 / OUTER
        && rayAt(row, angle + span) < 1.0 / OUTER) continue;

      vec3 last = vec3(0.0);
      for (int i = 0; i <= SLICES; ++i) {
        float phi = angle + span * (float(i) / float(SLICES) * 2.0 - 1.0);
        float v = rayAt(row, max(phi, 0.0));
        float r = 1.0 / max(v, 0.02);
        vec3 p = r * (cos(phi) * vec3(0.0, 0.0, 1.0) + sin(phi) * away);
        vec3 stride = p - last;
        last = p;
        if (i == 0 || v >= 0.49 || r > OUTER + 2.0 || r < 2.6) continue;

        float height = dot(p, uAxis);
        float around = atan(dot(p, c), dot(p, a));
        float bump;
        vec3 crest = shock(r, around, bump);
        vec2 bass = bassAt(r);
        float thick = 0.030 * r * (0.8 + bass.x * 0.8) + 0.05;
        float layer = (height - bump) / thick;
        float density = exp(-layer * layer);
        if (density < 0.01) continue;

        float gas = streaks(r, around, height);
        float arms = 0.5 + 0.5 * cos(2.0 * (around - uFlow * 0.16) + log(r) * 5.5);
        float contrast = pow(smoothstep(0.33, 0.70, gas), 1.5);
        contrast *= mix(1.0, 0.30 + 1.25 * arms * arms, 0.25 + 0.6 * uVariants.z);
        float edge = smoothstep(2.8, INNER + 0.9, r) * (1.0 - smoothstep(reach * 0.50, reach, r));
        density *= edge * (0.035 + 1.45 * contrast * (1.0 - 0.5 * min(crest.z, 1.0)) + crest.x * 0.9);

        // Ripples stay clear of the kicks' rings.
        float ripple = bass.y * (1.0 - min(crest.x * 2.0 + crest.z, 1.0));
        float heat = pow(INNER / max(r, INNER), 0.95);

        // Gas coming toward the viewer looks brighter and hotter.
        vec3 along = normalize(cross(uAxis, p));
        float speed = min(1.0 / sqrt(max(r - 2.0, 1.5)), 0.62);
        float toward = -dot(along, normalize(stride)) * speed;
        float shift = sqrt(max(1.0 - 2.4 / r, 0.04)) / (1.0 - toward * 0.82);
        heat *= shift;

        float level = heat * heat * shift * 1.5 * (0.46 + uDrive * 0.35 + uMids * 0.45);
        level *= 1.0 - 0.35 * min(crest.z, 1.0);
        level *= 1.0 + uSwell * 0.15 + bass.x * 0.45 + ripple * 0.45;
        heat += ripple * 0.08;
        // A build takes the light from the outside in.
        level *= 1.0 - uDrain * (0.78 + 0.17 * smoothstep(5.0, 11.0, r));
        float front = exp(-pow((r - dropFront()) * 0.28, 2.0)) * dropFade();
        level += crest.x * (3.4 + 1.0 * contrast) * (0.45 + 0.55 * shift) + front * 1.1;
        heat = max(heat, crest.x * 0.45 + crest.y * 0.45 + 0.38 * min(crest.x * 4.0, 1.0)) + front * 0.5;
        heat += uDrop.y * exp(-uDrop.x * 1.6) * 0.16;

        float depth = density * length(stride) * 0.34;
        light += through * glow(heat) * level * depth * 1.5;
        through *= exp(-depth * 1.9);
      }
      if (through < 0.02) break;
    }

    // Behind everything: faint gas, bent around the hole like the rest.
    float shadow = smoothstep(CRITICAL - 0.01, CRITICAL + 0.05, b);
    if (shadow > 0.0 && through > 0.05) {
      float low;
      float turn = 1.2;
      for (int i = 0; i < 5; ++i) {
        low = rayAt(row, turn);
        if (low < 0.012) break;
        turn += 0.42;
      }
      vec3 sky = cos(turn) * vec3(0.0, 0.0, 1.0) + sin(turn) * away;
      float voice = max(uVocal * 0.85, uMids * (1.0 - uDrive) * 0.6);
      float cloud = noise3(sky * 0.33 + vec3(uTime * 0.002, 0.0, 0.2)) * 0.65 + noise3(sky * 0.9 + 0.4) * 0.35;
      cloud = smoothstep(0.46, 0.92, cloud);
      light += mix(deepTone(), uSecondary, 0.25) * cloud * (0.010 + voice * 0.085) * shadow * through;
    }

    gl_FragColor = vec4(light, through);
  }
`;

/** The gas at full size, with the ring of light at the shadow's edge. */
export const blackHoleRingFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;
  uniform sampler2D uGas;

  void main() {
    vec4 gas = textureLod(uGas, vUv, 0.0);
    vec2 at = (vUv - 0.5) * uResolution / min(uResolution.x, uResolution.y) / (uZoom * LENS);
    float slope = length(at);
    float off = MAX_B * slope / sqrt(1.0 + slope * slope) - CRITICAL;
    // Light that circled the hole before getting out.
    float ring = exp(-abs(off) * (off > 0.0 ? 7.0 : 26.0)) * gas.a * gas.a
      * (0.16 + uSwell * 0.75 + uTension * 0.9 + uDrain * 0.8 + dropFade());
    gl_FragColor = vec4(gas.rgb + paleTone() * ring, 1.0);
  }
`;

const pointPrelude = /* glsl */ `
  ${common}
  attribute vec4 seed;
  uniform float uDefocus;
  varying vec3 vLight;
  varying float vBokeh;
  ${scatter}

  void hide() {
    vLight = vec3(0.0);
    vBokeh = 0.0;
    gl_PointSize = 1.0;
    gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
  }

  // Draws a particle where its bent light arrives. Every particle has a
  // second image, seen around the far side of the hole.
  void emit(vec3 p, vec3 light, float size, bool second) {
    float r = length(p);
    float flatLength = length(p.xy);
    if (r < 2.15 || max(max(light.r, light.g), light.b) < 0.0005) { hide(); return; }
    float angle = atan(flatLength, p.z);
    vec2 away = flatLength > 1e-4 ? p.xy / flatLength : vec2(1.0, 0.0);
    if (second) {
      angle = TAU - angle;
      away = -away;
    }
    float b = r * textureLod(uImages, vec2(
      (angle / TAU * ${(IMAGE_ANGLES - 1).toFixed(1)} + 0.5) / ${IMAGE_ANGLES.toFixed(1)},
      (sqrt(2.0 / r) * ${(IMAGE_DEPTHS - 1).toFixed(1)} + 0.5) / ${IMAGE_DEPTHS.toFixed(1)}), 0.0).r;
    float sine = b / MAX_B;
    if (sine > 0.93) { hide(); return; }
    float near = length(p - vec3(0.0, 0.0, CAMERA)) / CAMERA;
    if (near < 0.12) { hide(); return; }

    float side = min(uResolution.x, uResolution.y);
    float unit = side / 1080.0;
    float sharp = size * unit / near;
    float blur = abs(1.0 / near - 1.0) * uDefocus * side;
    float wide = min(sqrt(sharp * sharp + blur * blur), 40.0 * unit);
    float drawn = max(wide, 1.35);
    vLight = light * (sharp * sharp) / (drawn * drawn);
    vBokeh = smoothstep(4.0, 12.0, drawn);
    gl_PointSize = drawn;
    vec2 at = away * sine / sqrt(1.0 - sine * sine) * LENS * uZoom;
    gl_Position = vec4(at * 2.0 * side / uResolution, 0.0, 1.0);
  }
`;

/**
 * Hats, and grain for the gas: motes on real orbits. Each lives for a few
 * turns, sinking toward the hole, so builds can drag the whole disk in.
 */
export const blackHoleMoteVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    vec3 a, c;
    diskBasis(a, c);
    float life = uInfall * (2.2 + 1.6 * seed.w) + seed.z;
    float lap = floor(life);
    float age = fract(life);
    float birth = hash1(seed.x * 91.7 + lap * 1.31);
    float r0 = 5.8 * exp(birth * 1.42);
    float r = mix(r0, max(r0 * 0.62, 3.6), age * age);
    float around = seed.y * TAU + lap * 2.4 + uFlow * orbitRate(r0) * (1.0 + 0.25 * age);
    float bump;
    vec3 crest = shock(r, around, bump);
    float height = bump + bell(fract(seed.x * 331.0), fract(seed.w * 127.0)) * 0.030 * r * (0.7 + bassAt(r).x);
    vec3 p = r * (cos(around) * a + sin(around) * c) + height * uAxis;

    vec3 along = normalize(cross(uAxis, p));
    float toward = dot(along, normalize(vec3(0.0, 0.0, CAMERA) - p)) / sqrt(max(r - 2.0, 1.5));
    float shift = 1.0 / (1.0 - toward * 0.82);
    float heat = pow(INNER / max(r, INNER), 0.8) * shift;
    float grain = fract(seed.y * 173.0);
    float front = exp(-pow((r - dropFront()) * 0.28, 2.0)) * dropFade();
    float level = (0.05 + 0.30 * heat * heat) * (0.4 + uDrive * 0.6) * shift * shift;
    level *= (1.0 - uDrain * 0.45) * (1.0 - 0.85 * smoothstep(14.0, 22.0, r));
    level += crest.x * 2.6 + front * 2.0 + uTension * 0.22;
    float fade = smoothstep(0.0, 0.12, age) * smoothstep(1.0, 0.8, age);

    float spark = 0.0;
    for (int i = 0; i < ${HAT_SLOTS}; ++i) {
      if (uGlints[i].y > 0.0) spark += step(0.988, hash1(seed.y * 917.0 + uGlints[i].x)) * uGlints[i].y;
    }
    vec3 light = glow(heat * 0.8 + crest.x * 0.5 + front * 0.5) * level * (0.25 + 1.5 * grain * grain);
    light += paleTone() * spark * exp(-log(r / INNER) * 1.1) * (2.0 + 22.0 * grain * grain * grain);
    light *= fade * mix(1.0, 0.35, smoothstep(13.0, 21.0, r));
    emit(p, light, 1.5 + spark * 0.5, fract(seed.w * 4.0) < 0.22);
  }
`;

/**
 * Downbeats: two jets along the axis, wound tight by the spinning disk. Each
 * downbeat sends a knot up them.
 */
export const blackHoleJetVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    vec3 a, c;
    diskBasis(a, c);
    float end = seed.w < 0.5 ? 1.0 : -1.0;
    float run = fract(seed.x + uTime * (0.22 + 0.20 * seed.y));
    float reach = 2.6 + 30.0 * run * run;
    float spread = fract(seed.y * 71.0);
    float wind = seed.z * TAU + log(reach) * 2.6 - uFlow * 1.4;
    // Matter gathers on two loose strands wound around the core.
    wind -= 0.42 * sin(2.0 * seed.z * TAU) ;
    float width = (0.10 + reach * 0.058) * (0.06 + spread * spread);
    width *= 1.0 + uJet * 0.22;
    vec3 p = end * uAxis * reach + width * (cos(wind) * a + sin(wind) * c);
    p += (vec3(noise3(p * 0.03 + uTime * 0.02), noise3(p * 0.03 + 0.4), noise3(p * 0.03 + 0.7)) - 0.5) * reach * (0.02 + 0.16 * spread);

    float knot = exp(-pow((reach - 2.0 - uJetAge * 38.0) * 0.20, 2.0) - uJetAge * 1.3);
    float tone = spectrum(clamp(run * 0.85 + 0.04, 0.0, 0.95));
    float power = dot(vec3(0.42, 1.0, 0.50), uVariants);
    float after = uDrop.y * exp(-uDrop.x / 5.0) * uDrive;
    float level = ((0.05 + tone * 0.30) * (0.35 + uJet * 1.9) + knot * 2.0) * power;
    level += after * 0.55 * (0.3 + tone);
    level *= exp(-reach * 0.075) * smoothstep(2.6, 7.0, reach) * (1.0 - smoothstep(0.8, 1.0, run));
    level *= 1.0 - uDrain * 0.8;
    vec3 tint = mix(hotTone(), paleTone(), clamp(0.95 - spread * 0.9 + knot * 0.4, 0.0, 1.0));
    emit(p, tint * level * (0.35 + fract(seed.z * 53.0)), 1.6, fract(seed.w * 4.0) < 0.10);
  }
`;

/**
 * Snares and claps: magnetic loops snap off the disk. Their feet stay in the
 * orbiting gas while the arch between them swells and tears.
 */
export const blackHoleFlareVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    int slot = int(min(floor(seed.w * ${SNARE_SLOTS.toFixed(1)}), ${(SNARE_SLOTS - 1).toFixed(1)}));
    vec3 flare = uFlares[slot];
    if (flare.z < 0.002) { hide(); return; }
    vec3 a, c;
    diskBasis(a, c);
    float loop = floor(seed.x * 150.0);
    float site = floor(loop / 50.0);
    float age = flare.y;
    float r0 = 6.5 + 7.5 * hash1(site * 3.7 + flare.x) + 2.4 * (hash1(loop * 1.9 + flare.x) - 0.5);
    float base = hash1(site * 7.1 + flare.x * 1.7) * TAU + (hash1(loop * 2.3 + flare.x) - 0.5) * 0.22;
    float wide = 0.10 + 0.16 * hash1(loop * 5.1 + flare.x);
    float along = seed.y * 2.0 - 1.0;
    float grown = 1.0 - exp(-age * 5.0);
    float arch = (1.0 - along * along);
    float tall = r0 * (0.10 + 0.34 * hash1(loop * 8.3 + flare.x)) * (0.35 + grown);
    float torn = age * age * 5.0 * seed.z;

    float around = base + along * wide * (1.0 + age * 0.6) + age * 1.1 * orbitRate(r0);
    float end = hash1(site * 9.7 + flare.x) < 0.65 ? 1.0 : -1.0;
    float r = r0 + arch * tall * 0.35 + (fract(seed.z * 91.0) - 0.5) * 0.34;
    vec3 p = r * (cos(around) * a + sin(around) * c) + end * uAxis * (arch * tall + torn * arch);
    p += (vec3(noise3(p * 0.06), noise3(p * 0.06 + 0.37), noise3(p * 0.06 + 0.71)) - 0.5) * (0.9 + age * 7.0);

    float level = flare.z * (0.7 + 1.6 * exp(-age * 12.0)) * (0.35 + 0.8 * arch);
    vec3 tint = mix(paleTone(), hotTone(), clamp(age * 2.2 + seed.z * 0.3, 0.0, 0.9));
    emit(p, tint * level * (0.3 + 1.4 * seed.z * seed.z), 1.6, fract(seed.w * 12.0) < 0.2);
  }
`;

/**
 * The drop: the disk throws off a shell. It leaves mostly along the plane,
 * folded into filaments, and hangs around the hole for several bars.
 */
export const blackHoleDropVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    float age = uDrop.x;
    vec3 a, c;
    diskBasis(a, c);
    vec3 dir = onSphere(seed.x, seed.y);
    vec3 id = vec3(uDrop.z * 0.137);
    // Pull particles toward the creases of a noise field to make filaments.
    vec3 q = dir * 0.50 + id;
    for (int i = 0; i < 2; ++i) {
      vec3 slope = vec3(noise3(q + vec3(0.02, 0.0, 0.0)), noise3(q + vec3(0.0, 0.02, 0.0)), noise3(q + vec3(0.0, 0.0, 0.02))) - noise3(q);
      float crease = noise3(q) - 0.5;
      dir = normalize(dir - slope * sign(crease) * min(abs(crease) * 14.0, 1.6) * min(age * 1.6, 1.0));
      q = dir * 0.50 + id;
    }
    float depth = noise3(dir * 0.8 + id * 1.7);
    float polar = abs(dir.z);
    float gas = 4.0 + (19.0 * (1.0 - exp(-age * 0.9)) + age * 0.6)
      * (0.40 + depth * 0.95 + (fract(seed.z * 37.0) - 0.5) * (0.05 + 0.4 * seed.w * seed.w));
    gas *= 1.0 - 0.25 * polar;
    float turn = age * 1.6 * orbitRate(max(gas, INNER)) + atan(dir.y, dir.x);
    float flatness = sqrt(1.0 - dir.z * dir.z);
    vec3 p = gas * (flatness * (cos(turn) * a + sin(turn) * c) + dir.z * uAxis);

    float level = uDrop.y * (exp(-age / 3.6) * 0.34 + exp(-age * 3.2) * 0.8) * smoothstep(0.0, 0.05, age);
    float heat = exp(-age * 1.3) * 0.7 + 0.45 * smoothstep(0.75, 0.3, depth) + 0.1;
    emit(p, glow(heat) * level * (0.3 + 1.4 * fract(seed.w * 211.0)), 1.6, fract(seed.w * 4.0) < 0.18);
  }
`;

/** Distant dust behind the hole, smeared into arcs where its light bends. */
export const blackHoleDustVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    vec3 dir = onSphere(seed.x, seed.y);
    dir.z = -abs(dir.z);
    vec3 p = dir * mix(26.0, 90.0, seed.z);
    float turn = uTime * 0.006;
    p.xz = mat2(cos(turn), -sin(turn), sin(turn), cos(turn)) * p.xz;
    float voice = max(uVocal * 0.85, uMids * (1.0 - uDrive) * 0.6);
    float level = (0.10 + voice * 0.8) * (0.2 + 1.6 * pow(seed.w, 10.0));
    level *= 1.0 - uDrain * 0.6;
    emit(p, mix(deepTone(), paleTone(), 0.45 + 0.4 * seed.w) * level, 3.2, fract(seed.x * 57.0) < 0.5);
  }
`;

export const blackHoleGradeFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;
  uniform sampler2D uPicture;
  uniform sampler2D uBloom;
  ${filmGrade}

  void main() {
    float side = min(uResolution.x, uResolution.y);
    vec2 c = (vUv - 0.5) * uResolution / side;
    float r = length(c);
    vec2 outward = c / max(r, 1e-4);
    // The drop sends a gravitational wave through the picture itself. It
    // stretches space one way while squeezing it the other.
    float wave = uDrop.y * exp(-uDrop.x * 1.5);
    float behind = uDrop.x * 1.25 - r;
    float ripple = sin(behind * 34.0) * smoothstep(0.0, 0.07, behind) * exp(-max(behind, 0.0) * 4.5);
    float stretch = 0.7 + 0.5 * cos(2.0 * atan(c.y, c.x + 1e-5) + uDrop.z);
    vec2 bend = outward * ripple * stretch * wave * 0.016 * smoothstep(0.08, 0.22, r);
    vec2 at = vUv - bend * side / uResolution;
    vec2 split = (outward * r * r * 0.0016 + bend * 0.07) * side / uResolution;
    vec3 light = vec3(
      textureLod(uPicture, at - split, 0.0).r,
      textureLod(uPicture, at, 0.0).g,
      textureLod(uPicture, at + split, 0.0).b);
    light += textureLod(uBloom, at, 0.0).rgb;
    light *= 1.0 - uTension * 0.45 * smoothstep(0.22, 0.85, r);
    light *= 1.0 - 0.45 * smoothstep(0.35, 1.15, r);
    gl_FragColor = vec4(develop(light * 1.4, gl_FragCoord.xy, uTime), 1.0);
    #include <colorspace_fragment>
  }
`;
