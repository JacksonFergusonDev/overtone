import { filmGrade, scatter } from "./hdrShaders";
import { HAT_SLOTS, KICK_SLOTS, SNARE_SLOTS } from "./hitHistory";

/**
 * Fractal's shaders: a 3D ray-marched sculpted fractal monolith floating in
 * deep obsidian space, rendered in linear HDR with bloom, orbiting 3D dust
 * motes, and AgX film grading.
 *
 * All look parameters, camera basis vectors, and per-hit curves are
 * precomputed on the CPU in `FractalMotion`, so the fragment shader runs
 * branchlessly with a bounding-sphere early-out and distance-adaptive detail.
 */

const FOCAL = 1.18;
const BOUND_RADIUS = 1.98;

const common = /* glsl */ `
  precision highp float;
  precision highp sampler3D;

  uniform vec2 uResolution;
  uniform float uTime;
  uniform sampler3D uNoise;
  uniform sampler2D uSpectrum;

  uniform vec4 uShocks[${KICK_SLOTS}];
  uniform vec3 uArcs[${SNARE_SLOTS}];
  uniform vec2 uGlints[${HAT_SLOTS}];
  uniform vec3 uDrop;

  uniform float uBassSwell;
  uniform float uBassPitch;
  uniform float uBassPhase;
  uniform float uMidArticulation;
  uniform float uMelodyShift;
  uniform float uHighShimmer;
  uniform float uFlux;
  uniform float uDownbeatPulse;
  uniform float uTension;
  uniform float uDrive;
  uniform float uChamberOpen;
  uniform float uDepthFlow;
  uniform float uOrbitAngle;

  uniform float uFoldScale;
  uniform vec3 uFoldOffset;
  uniform vec2 uFoldAngles;
  uniform vec4 uShapeWeights;

  uniform vec3 uDeepColor;
  uniform vec3 uMidColor;
  uniform vec3 uAccentColor;

  uniform vec3 uCamPos;
  uniform vec3 uCamRight;
  uniform vec3 uCamUp;
  uniform vec3 uCamForward;
  uniform float uZoom;

  const float TAU = 6.28318530718;
  const float FOCAL = ${FOCAL.toFixed(2)};
  const float BOUND_R = ${BOUND_RADIUS.toFixed(2)};

  float noise3(vec3 p) {
    return textureLod(uNoise, p, 0.0).r;
  }
`;

export const fractalWorldFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;

  mat2 rot2(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
  }

  // Smooth absolute value gives beveled architectural ridges that catch
  // specular light cleanly without sub-pixel aliasing.
  vec3 sabs(vec3 v, float k) {
    return sqrt(v * v + k * k) - k;
  }

  float smax(float a, float b, float k) {
    float h = max(k - abs(a - b), 0.0) / k;
    return max(a, b) + h * h * k * 0.25;
  }

  float sdRoundBox(vec3 p, vec3 b, float r) {
    vec3 q = abs(p) - b;
    return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0) - r;
  }

  float sdOctahedron(vec3 p, float s) {
    p = abs(p);
    return (p.x + p.y + p.z - s) * 0.57735027;
  }

  float sdTorus(vec3 p, vec2 t) {
    vec2 q = vec2(length(p.xz) - t.x, p.y);
    return length(q) - t.y;
  }

  /**
   * Unified 3D hybrid IFS/Mandelbox/Apollonian/Menger SDF.
   * Continuous weights in uShapeWeights morph the same physical matter
   * seamlessly between all five architectures without crossfading images.
   * Returns distance; writes orbit traps into \`traps\`:
   *   x: core cavity trap, y: structural rib/vein trap,
   *   z: bevel/edge ridge trap, w: radial fold density.
   */
  float mapFractal(vec3 p, out vec4 traps) {
    vec3 z = p;
    float dr = 1.0;

    float boxW = uShapeWeights.x;
    float sphereW = uShapeWeights.y;
    float planeW = uShapeWeights.z;
    float primMix = uShapeWeights.w;

    mat2 rXY = rot2(uFoldAngles.x);
    mat2 rYZ = rot2(uFoldAngles.y);
    // Subtle monotonic internal twist driven by depthFlow so chambers live and breathe
    float flowTwist = sin(uDepthFlow * 0.35) * 0.06;
    mat2 rFlow = rot2(flowTwist);

    float trapCore = 1e4;
    float trapRib = 1e4;
    float trapEdge = 1e4;
    float trapAccum = 0.0;

    for (int i = 0; i < 6; i++) {
      // 1. Smooth reflection fold (beveled symmetry)
      z = sabs(z, 0.028);

      // 2. Octahedral / Menger reflection planes (continuous weight)
      if (planeW > 0.01) {
        float d1 = min(0.0, z.x - z.y) * planeW;
        z.xy += vec2(-d1, d1);
        float d2 = min(0.0, z.x - z.z) * planeW;
        z.xz += vec2(-d2, d2);
        float d3 = min(0.0, z.y - z.z) * planeW;
        z.yz += vec2(-d3, d3);
      }

      // 3. Mandelbox clamping fold (continuous weight)
      if (boxW > 0.01) {
        vec3 boxed = clamp(z, -1.0, 1.0) * 2.0 - z;
        z = mix(z, boxed, boxW * 0.85);
      }

      // 4. Apollonian spherical inversion (continuous weight)
      if (sphereW > 0.01) {
        float r2 = dot(z, z);
        float inv = clamp(1.12 / max(r2, 0.24), 1.0, 4.0);
        float k = mix(1.0, inv, sphereW * 0.72);
        z *= k;
        dr *= k;
      }

      // 5. Articulated per-iteration rotations
      z.xy = rXY * z.xy;
      z.yz = rYZ * z.yz;
      if (i == 1 || i == 3) {
        z.xz = rFlow * z.xz;
      }

      // 6. Scale and architectural translation
      z = z * uFoldScale - uFoldOffset * (uFoldScale - 1.0);
      dr = dr * uFoldScale + 1.0;

      // Record orbit traps for lighting and musical accentuation
      float lenZ = length(z);
      trapCore = min(trapCore, lenZ);
      float rib = min(length(z.xy), min(length(z.yz), length(z.xz)));
      trapRib = min(trapRib, rib);
      trapEdge = min(trapEdge, abs(z.y) + abs(z.x) * 0.35);
      trapAccum += exp(-lenZ * 0.65);
    }

    // Morph smoothly across three base primitives: box lattice -> octahedron -> torus
    float dBox = sdRoundBox(z, vec3(0.74), 0.11);
    float dOct = sdOctahedron(z, 1.12);
    float dTor = sdTorus(z.xzy, vec2(0.68, 0.27));
    float dPrim = primMix < 0.5
      ? mix(dBox, dOct, primMix * 2.0)
      : mix(dOct, dTor, (primMix - 0.5) * 2.0);

    float d = (dPrim / dr) * 0.82;

    // Keep the fractal a centered 3D monolith surrounded by deep darkness
    float outerRadius = 1.62 + uBassSwell * 0.06 + uChamberOpen * 0.08;
    d = smax(d, length(p) - outerRadius, 0.14);

    // Hollow out an illuminated inner sanctum so you see deep inside the structure
    float innerRadius = clamp(0.30 + uChamberOpen * 0.10 - uTension * 0.10 + uBassSwell * 0.04, 0.16, 0.48);
    d = smax(d, -(length(p) - innerRadius), 0.12);

    traps = vec4(trapCore, trapRib, trapEdge, trapAccum / 6.0);
    return d;
  }

  float mapDist(vec3 p) {
    vec4 unused;
    return mapFractal(p, unused);
  }

  // Fast 4-tap tetrahedral normal with distance-adaptive epsilon
  vec3 calcNormal(vec3 p, float eps) {
    const vec2 e = vec2(1.0, -1.0);
    return normalize(
      e.xyy * mapDist(p + e.xyy * eps) +
      e.yyx * mapDist(p + e.yyx * eps) +
      e.yxy * mapDist(p + e.yxy * eps) +
      e.xxx * mapDist(p + e.xxx * eps)
    );
  }

  // 3-tap sculptural ambient occlusion
  float calcAO(vec3 p, vec3 n) {
    float occ = 0.0;
    float weight = 0.55;
    for (int i = 1; i <= 3; i++) {
      float h = 0.045 * float(i) * float(i);
      float d = mapDist(p + n * h);
      occ += max(0.0, h - d) * weight;
      weight *= 0.55;
    }
    return clamp(1.0 - occ * 2.4, 0.12, 1.0);
  }

  // Evaluate kick shockwaves at 3D radial distance r
  float kickWaveAt(float r, out float youth) {
    float sum = 0.0;
    youth = 0.0;
    for (int i = 0; i < ${KICK_SLOTS}; i++) {
      vec4 s = uShocks[i];
      if (s.y <= 0.002) continue;
      float dist = abs(r - s.x);
      float band = exp(-(dist * dist) / max(s.z * s.z * 0.36, 0.004));
      sum += s.y * band;
      youth = max(youth, s.w * band);
    }
    return sum;
  }

  // Evaluate snare/clap localized ridge arcs on outer facets
  float snareArcAt(vec3 p, vec3 n, float r, float ridgeMask) {
    float sum = 0.0;
    float outerMask = smoothstep(0.42, 0.95, r) * ridgeMask;
    if (outerMask <= 0.001) return 0.0;
    vec3 dir = normalize(p + 1e-4);
    for (int i = 0; i < ${SNARE_SLOTS}; i++) {
      vec3 a = uArcs[i];
      if (a.z <= 0.002) continue;
      // Deterministic 3D directional lobe per snare hit
      float s = a.x;
      vec3 lobe = normalize(vec3(
        sin(s * 1.73),
        cos(s * 2.31),
        sin(s * 3.17 + 1.1)
      ));
      float align = smoothstep(0.25, 0.92, dot(dir, lobe) * 0.65 + dot(n, lobe) * 0.35);
      float sweep = smoothstep(0.0, 0.35, a.y);
      sum += a.z * align * sweep;
    }
    return sum * outerMask;
  }

  // Evaluate hi-hat crystalline micro-shimmer along sharp ridges
  float hatGlintAt(vec3 p, vec3 n, vec3 viewDir, float edgeMask) {
    float spec = pow(max(0.0, 1.0 - abs(dot(n, viewDir))), 3.0);
    float micro = noise3(p * 3.8 + vec3(0.0, uDepthFlow * 0.08, 0.0));
    float sparkle = smoothstep(0.56, 0.88, micro) * edgeMask * (0.35 + 0.65 * spec);

    float burst = 0.0;
    for (int i = 0; i < ${HAT_SLOTS}; i++) {
      vec2 g = uGlints[i];
      if (g.y <= 0.002) continue;
      float patchVal = noise3(p * 2.4 + vec3(g.x * 0.13, g.x * 0.07, g.x * 0.19));
      burst += g.y * smoothstep(0.58, 0.90, patchVal);
    }
    return sparkle * (uHighShimmer * 0.75 + burst * 2.2);
  }

  void main() {
    float minDim = max(min(uResolution.x, uResolution.y), 1.0);
    vec2 uv = (vUv - 0.5) * (uResolution / minDim);

    vec3 ro = uCamPos;
    vec3 rd = normalize(uCamForward * FOCAL + uv.x * uCamRight + uv.y * uCamUp);

    // Deep obsidian background so UI controls remain legible everywhere
    vec3 col = vec3(0.006, 0.008, 0.014);

    // Analytic bounding-sphere intersection for fast empty-space early-out
    float b = dot(ro, rd);
    float c = dot(ro, ro) - BOUND_R * BOUND_R;
    float disc = b * b - c;

    // Warm inner-sanctum core light color, shifted subtly by melody/mids
    vec3 coreColor = mix(uMidColor, uAccentColor, uMelodyShift * 0.24);
    vec3 hotCore = mix(coreColor, vec3(1.0, 0.96, 0.90), 0.45);

    // Drop expanding illumination wave front (3D distance falloff, never full-screen flash)
    float dropFront = 0.22 + 2.4 * (1.0 - exp(-uDrop.x * 2.1));
    float dropFade = uDrop.y * exp(-uDrop.x * 1.45) * smoothstep(0.0, 0.04, uDrop.x);

    if (disc > 0.0) {
      float sqrtDisc = sqrt(disc);
      float tNear = max(0.0, -b - sqrtDisc);
      float tFar = -b + sqrtDisc;

      float t = tNear;
      bool hit = false;
      vec4 traps = vec4(0.0);
      float volGlow = 0.0;
      float volShock = 0.0;

      for (int i = 0; i < 60; i++) {
        vec3 p = ro + rd * t;
        float d = mapFractal(p, traps);
        float r = length(p);

        // Soft volumetric sanctum glow when rays pass near the hollow center
        float coreProximity = exp(-r * r * 3.8);
        volGlow += coreProximity * 0.022 * (0.35 + uBassSwell * 0.95 + uTension * 0.45 + dropFade * 1.2);

        // Distance-adaptive hit threshold keeps edges smooth and prevents crawling
        float eps = max(0.0009, t * 0.0016);
        if (d < eps) {
          hit = true;
          break;
        }

        // Volumetric hint of passing kick shockwaves inside cavities
        if (r < 1.55) {
          float yOut;
          volShock += kickWaveAt(r, yOut) * exp(-d * 6.5) * 0.024;
        }

        t += max(d, eps);
        if (t > tFar) break;
      }

      if (hit) {
        vec3 p = ro + rd * t;
        float r = length(p);
        float normalEps = max(0.0014, t * 0.0024);
        vec3 n = calcNormal(p, normalEps);
        float ao = calcAO(p, n);
        vec3 viewDir = -rd;

        // 1. Sculpted mineral/crystal base lighting
        vec3 keyDir = normalize(vec3(0.55, 0.72, 0.42));
        vec3 rimDir = normalize(vec3(-0.68, 0.38, -0.62));
        float keyDiff = max(0.0, dot(n, keyDir));
        float rimDiff = max(0.0, dot(n, rimDir));
        float fresnel = pow(clamp(1.0 - max(0.0, dot(n, viewDir)), 0.0, 1.0), 3.4);

        vec3 halfKey = normalize(keyDir + viewDir);
        float specKey = pow(max(0.0, dot(n, halfKey)), 36.0);
        vec3 halfRim = normalize(rimDir + viewDir);
        float specRim = pow(max(0.0, dot(n, halfRim)), 24.0);

        // Builds pull outer ambient light inward to raise tension
        float ambientDim = 1.0 - uTension * 0.52;
        vec3 surface = uDeepColor * (0.35 + 1.15 * keyDiff * ambientDim) * ao;
        surface += mix(uDeepColor, coreColor, 0.35) * rimDiff * 0.24 * ao * ambientDim;
        surface += mix(coreColor, uAccentColor, 0.55) * fresnel * (0.28 + 0.22 * uDrive) * ao;
        surface += vec3(0.95, 0.97, 1.0) * (specKey * 0.28 + specRim * 0.16) * ao;

        // 2. Sustained bass & sub-bass warm internal sanctum illumination
        float coreFalloff = exp(-r * 2.05);
        float bassPulse = 0.75 + 0.25 * sin(uBassPhase - r * 3.2);
        float cavityMask = exp(-traps.x * 1.65);
        float coreLight =
          coreFalloff *
          (0.32 + uBassSwell * 1.65 * bassPulse + uTension * 0.55) *
          (0.45 + 0.55 * cavityMask);
        surface += mix(coreColor, hotCore, clamp(uBassSwell * 0.7 + uTension * 0.4, 0.0, 1.0)) * coreLight;

        // 3. Mids & melody illuminating orbital trap ribs / veins
        float ribMask = exp(-traps.y * 5.2);
        float ribLight =
          ribMask *
          (0.14 + uMidArticulation * 0.95 + uFlux * 0.35) *
          (0.55 + 0.45 * ao) *
          exp(-r * 0.45);
        surface += mix(coreColor, uAccentColor, 0.32 + uMelodyShift * 0.48) * ribLight;

        // 4. Kick traveling radial shockwaves propagating outward through the folds
        float shockYouth;
        float kickWave = kickWaveAt(r, shockYouth);
        if (kickWave > 0.001) {
          float foldCatch = 0.42 + 0.58 * ribMask + 0.35 * fresnel;
          vec3 shockTint = mix(coreColor, hotCore, 0.35 + shockYouth * 0.5);
          surface += shockTint * kickWave * foldCatch * 2.15 * exp(-r * 0.25);
        }

        // 5. Snare / clap crisp localized ridge arcs on outer facets
        float ridgeMask = clamp(fresnel * 1.4 + exp(-traps.z * 6.5) * 0.8, 0.0, 1.0);
        float snareArc = snareArcAt(p, n, r, ridgeMask);
        if (snareArc > 0.001) {
          vec3 arcTint = mix(uAccentColor, vec3(1.0, 0.98, 0.96), 0.42);
          surface += arcTint * snareArc * 2.6;
        }

        // 6. Hi-hat & highs crystalline micro-shimmer along delicate edges
        float edgeMask = clamp(exp(-traps.z * 7.0) + fresnel * 0.5, 0.0, 1.0);
        float hatSpark = hatGlintAt(p, n, viewDir, edgeMask);
        if (hatSpark > 0.001) {
          surface += mix(uAccentColor, vec3(1.0), 0.6) * hatSpark * 1.55;
        }

        // 7. Downbeat measured axial light breath through the center
        if (uDownbeatPulse > 0.005) {
          float axial = exp(-length(p.xy) * 2.5) * exp(-abs(p.z) * 0.65);
          surface += hotCore * axial * uDownbeatPulse * 0.95;
        }

        // 8. Drop expanding illumination shell (strictly local with 3D distance falloff)
        if (dropFade > 0.002) {
          float dWave = abs(r - dropFront);
          float shell = exp(-(dWave * dWave) / 0.14);
          float innerFlood = smoothstep(dropFront + 0.2, dropFront - 0.5, r) * exp(-r * 0.85);
          surface += mix(coreColor, hotCore, 0.55) * dropFade * (shell * 2.2 + innerFlood * 0.95) * (0.4 + 0.6 * ao);
        }

        // Atmospheric depth fog blending gracefully into obsidian darkness
        float fog = exp(-(t - tNear) * 0.42);
        col = mix(col, surface, clamp(fog, 0.0, 1.0));
      }

      // Add soft volumetric sanctum glow + cavity shock scatter (strictly bounded)
      vec3 volLight =
        coreColor * volGlow * (0.45 + 0.55 * uDrive + uTension * 0.3) +
        hotCore * volShock * 0.85;
      col += volLight * smoothstep(BOUND_R, 0.2, length(cross(ro, rd)));
    } else {
      // Subtle radial core aura just outside the bounding sphere, fading rapidly to black
      float closest = length(cross(ro, rd));
      float aura = exp(-closest * closest * 1.15) * (0.045 + uBassSwell * 0.06 + dropFade * 0.08);
      col += coreColor * aura * (1.0 - uTension * 0.4);
    }

    gl_FragColor = vec4(max(col, 0.0), 1.0);
  }
`;

/** Subtle 3D dust motes orbiting the fractal in deep space, catching hats & drops. */
export const fractalDustVertex = /* glsl */ `
  ${common}
  attribute vec4 seed;
  varying vec3 vLight;
  varying float vBokeh;
  ${scatter}

  void main() {
    vec3 dir = onSphere(seed.x, seed.y);
    float radius = mix(1.65, 3.6, pow(seed.z, 0.75));
    // Gentle monotonic orbit around the monolith
    float turn = uOrbitAngle * (0.18 + 0.15 * seed.w) + seed.x * TAU;
    float c = cos(turn);
    float s = sin(turn);
    dir.xz = mat2(c, -s, s, c) * dir.xz;

    vec3 p = dir * radius;
    vec3 rel = p - uCamPos;
    float z = dot(rel, uCamForward);

    if (z <= 0.15) {
      gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
      gl_PointSize = 0.0;
      vLight = vec3(0.0);
      vBokeh = 0.0;
      return;
    }

    float minDim = max(min(uResolution.x, uResolution.y), 1.0);
    vec2 screen = vec2(dot(rel, uCamRight), dot(rel, uCamUp)) * (FOCAL / z);
    vec2 ndc = screen * 2.0 * minDim / uResolution;
    gl_Position = vec4(ndc, 0.0, 1.0);

    // Subtle depth-of-field bokeh relative to the fractal center distance
    float focusDist = length(uCamPos);
    float defocus = clamp(abs(z - focusDist) * 0.35, 0.0, 1.0);
    vBokeh = defocus;
    float size = (1.6 + 2.4 * seed.w + defocus * 3.8) * (minDim / 1080.0);
    gl_PointSize = clamp(size, 1.0, 12.0);

    // Hats and drops gently ignite outer dust motes
    float hatBoost = 0.0;
    for (int i = 0; i < ${HAT_SLOTS}; i++) {
      vec2 g = uGlints[i];
      if (g.y <= 0.002) continue;
      float pick = fract(seed.w * 73.1 + g.x * 0.17);
      hatBoost += g.y * smoothstep(0.86, 0.98, pick);
    }

    float dropBoost = uDrop.y * exp(-uDrop.x * 1.8) * smoothstep(0.0, 0.08, uDrop.x);
    float alpha = (0.08 + uMidArticulation * 0.16 + hatBoost * 1.4 + dropBoost * 0.65)
      * (0.25 + 0.75 * pow(seed.w, 3.0))
      * (1.0 - uTension * 0.45)
      * smoothstep(4.2, 1.8, radius);

    vec3 tint = mix(uMidColor, uAccentColor, 0.35 + 0.55 * seed.w);
    vLight = tint * alpha;
  }
`;

export const fractalGradeFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;
  uniform sampler2D uPicture;
  uniform sampler2D uBloom;
  ${filmGrade}

  void main() {
    float side = max(min(uResolution.x, uResolution.y), 1.0);
    vec2 centered = (vUv - 0.5) * uResolution / side;
    float r = length(centered);
    vec2 outward = centered / max(r, 1e-4);

    // Very subtle optical lens dispersion at the periphery
    vec2 split = outward * r * r * 0.0011 * side / uResolution;
    vec3 light = vec3(
      textureLod(uPicture, vUv - split, 0.0).r,
      textureLod(uPicture, vUv, 0.0).g,
      textureLod(uPicture, vUv + split, 0.0).b
    );
    light += textureLod(uBloom, vUv, 0.0).rgb * 0.92;

    // Keep outer edges deeply dark so UI controls are always legible
    light *= 1.0 - uTension * 0.32 * smoothstep(0.24, 0.82, r);
    light *= 1.0 - 0.52 * smoothstep(0.36, 1.08, r);

    gl_FragColor = vec4(develop(light * 1.32, gl_FragCoord.xy, uTime), 1.0);
    #include <colorspace_fragment>
  }
`;
