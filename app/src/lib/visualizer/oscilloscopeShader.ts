import { FOURIER_PARTIALS } from "./frame";
import { filmGrade } from "./hdrShaders";
import { OSCILLOSCOPE_ROWS } from "./oscilloscope";

/**
 * Oscilloscope's shaders. The screen is a CRT face filling the window: curved
 * glass with an internal graticule, inside a bezel.
 *
 * Passes, in order: the beam alone in linear HDR, then the phosphor's
 * afterglow (the beam mixed into last frame's glow), then the face (glass,
 * graticule, bezel, beam, and afterglow) into `HdrStage`, then bloom, then a
 * filmic grade to the screen. The beam is far brighter than 1 at its core, so
 * its glow comes from the bloom rather than painted halos.
 */
const common = /* glsl */ `
  precision highp float;
  uniform vec2 uResolution;
  uniform float uTime;
  uniform vec3 uVariants;
  varying vec2 vUv;

  const float TAU = 6.28318530718;

  vec3 byLook(vec3 a, vec3 b, vec3 c) {
    return a * uVariants.x + b * uVariants.y + c * uVariants.z;
  }

  // The tube's faceplate bulges a little, so lines bow toward the corners.
  vec2 curvedAt(vec2 uv) {
    vec2 centered = uv * 2.0 - 1.0;
    return centered * (1.0 + 0.055 * dot(centered, centered));
  }

  // Signed distance to the edge of the rounded glass opening; negative inside.
  float glassEdge(vec2 curved) {
    vec2 box = abs(curved) - vec2(0.955, 0.935);
    return length(max(box, 0.0)) + min(max(box.x, box.y), 0.0) - 0.045;
  }

  // The glass mapped onto the 10-by-8 division graticule, -1 to 1 each way.
  vec2 scopeAt(vec2 curved) {
    return curved / vec2(0.94, 0.91);
  }

  // Each look is one phosphor: classic green, lab cyan, and green again.
  vec3 phosphor() {
    return byLook(vec3(0.18, 0.96, 0.52), vec3(0.20, 0.78, 1.0), vec3(0.16, 1.0, 0.44));
  }
`;

/** The beam alone, in linear HDR, inside the glass. */
export const oscilloscopeBeamFragment = /* glsl */ `
  ${common}
  uniform sampler2D uOscilloscope;
  uniform vec3 uPartials[${FOURIER_PARTIALS}];
  uniform float uDeconSpread;
  uniform float uReach[${OSCILLOSCOPE_ROWS}];

  const float ROWS = ${OSCILLOSCOPE_ROWS}.0;

  float sampleWave(float x, float row) {
    float cx = clamp(x, 0.0, 1.0);
    // Light smoothing across neighboring samples keeps the beam silky while
    // keeping transients crisp.
    float s = 0.008;
    float w0 = texture2D(uOscilloscope, vec2(cx, row)).r * 2.0 - 1.0;
    float w1 = (texture2D(uOscilloscope, vec2(clamp(cx - s, 0.0, 1.0), row)).r
      + texture2D(uOscilloscope, vec2(clamp(cx + s, 0.0, 1.0), row)).r) - 1.0;
    float w2 = (texture2D(uOscilloscope, vec2(clamp(cx - 2.0 * s, 0.0, 1.0), row)).r
      + texture2D(uOscilloscope, vec2(clamp(cx + 2.0 * s, 0.0, 1.0), row)).r) - 1.0;
    return w0 * 0.44 + w1 * 0.22 + w2 * 0.06;
  }

  // Light at distance dist from the beam's center line, where the trace has
  // slope factor norm. The core is far brighter than 1, a little halation
  // spreads in the glass, and the bloom does the rest. A beam that sweeps
  // fast leaves less light per unit of length, as on a real tube.
  float beam(float dist, float norm, float width) {
    float core = exp(-dist * dist / (width * width));
    float halation = exp(-dist / (width * 3.5)) * 0.09;
    return (core * 3.6 + halation) / pow(norm, 0.45);
  }

  // Beyond this distance from a trace's widest swing its light is negligible.
  const float MARGIN = 0.05;

  float waveBeam(vec2 q, float row, float reach, float amplitude, float yOffset, float width) {
    if (abs(q.y - yOffset) > reach * amplitude + MARGIN) return 0.0;
    float x = q.x * 0.5 + 0.5;
    float dx = 0.004;
    float y = sampleWave(x, row) * amplitude + yOffset;
    float yPrev = sampleWave(x - dx, row) * amplitude + yOffset;
    float yNext = sampleWave(x + dx, row) * amplitude + yOffset;
    // Slope in screen units, so the beam keeps an even thickness on steep edges.
    float slope = (yNext - yPrev) / (4.0 * dx);
    float norm = sqrt(1.0 + slope * slope);
    return beam(abs(q.y - y) / norm, norm, width);
  }

  // One band lane, which turns from the band's waveform into its pure partial.
  float laneBeam(
    vec2 q,
    float row,
    float reach,
    float bandAmp,
    vec3 partial,
    float partialAmp,
    float morph,
    float yOffset,
    float width
  ) {
    float bound = max(morph < 0.999 ? reach * bandAmp : 0.0, morph > 0.001 ? partial.y * partialAmp : 0.0);
    if (abs(q.y - yOffset) > bound + MARGIN) return 0.0;
    float x = q.x * 0.5 + 0.5;
    float wave = 0.0;
    float waveSlope = 0.0;
    if (morph < 0.999) {
      float dx = 0.004;
      wave = sampleWave(x, row) * bandAmp;
      waveSlope = (sampleWave(x + dx, row) - sampleWave(x - dx, row)) * bandAmp / (4.0 * dx);
    }
    float sine = 0.0;
    float sineSlope = 0.0;
    if (morph > 0.001) {
      float theta = partial.z + TAU * partial.x * x;
      float a = partial.y * partialAmp;
      sine = a * cos(theta);
      // Exact derivative in scope units (dq.x = 2 dx).
      sineSlope = -a * partial.x * 3.14159265 * sin(theta);
    }
    float y = mix(wave, sine, morph) + yOffset;
    float slope = mix(waveSlope, sineSlope, morph);
    float norm = sqrt(1.0 + slope * slope);
    return beam(abs(q.y - y) / norm, norm, width);
  }

  float sineBeam(vec2 q, vec3 partial, float amplitude, float yOffset, float width) {
    if (abs(q.y - yOffset) > partial.y * amplitude + MARGIN) return 0.0;
    float x = q.x * 0.5 + 0.5;
    float theta = partial.z + TAU * partial.x * x;
    float a = partial.y * amplitude;
    float y = a * cos(theta) + yOffset;
    float slope = -a * partial.x * 3.14159265 * sin(theta);
    float norm = sqrt(1.0 + slope * slope);
    return beam(abs(q.y - y) / norm, norm, width);
  }

  // The sum of the five partials: how close they come to the real waveform.
  float partialSumBeam(vec2 q, float amplitude, float yOffset, float width) {
    float bound = 0.0;
    for (int i = 0; i < ${FOURIER_PARTIALS}; i++) bound += uPartials[i].y;
    if (abs(q.y - yOffset) > bound * amplitude + MARGIN) return 0.0;
    float x = q.x * 0.5 + 0.5;
    float y = yOffset;
    float slope = 0.0;
    for (int i = 0; i < ${FOURIER_PARTIALS}; i++) {
      vec3 p = uPartials[i];
      float theta = p.z + TAU * p.x * x;
      float a = p.y * amplitude;
      y += a * cos(theta);
      slope += -a * p.x * 3.14159265 * sin(theta);
    }
    float norm = sqrt(1.0 + slope * slope);
    return beam(abs(q.y - y) / norm, norm, width);
  }

  void main() {
    vec2 curved = curvedAt(vUv);
    float edge = glassEdge(curved);
    if (edge > 0.02) {
      gl_FragColor = vec4(0.0, 0.0, 0.0, 1.0);
      return;
    }
    float inside = 1.0 - smoothstep(-0.008, 0.012, edge);
    vec2 scope = scopeAt(curved);
    float px = 2.0 / max(uResolution.y, 1.0);

    // Looks, which turn into each other rather than fading:
    // x: the waveform peels apart into four IFFT bands (Sub, Bass, Mids, Highs).
    // y: each band becomes its strongest pure sine, and a fifth splits out of
    //    the Highs, with the partials' sum drawn over the real waveform.
    // z: the bands fold back into one classic trace on the 0 V axis.
    float deconAmount = clamp(uVariants.x + uVariants.y, 0.0, 1.0);
    float fourierMorph = deconAmount > 0.0001 ? clamp(uVariants.y / deconAmount, 0.0, 1.0) : 0.0;
    float spread = uDeconSpread * deconAmount;

    // A fixed gain, like a scope's volts per division: the trace is exactly as
    // tall as the signal.
    float amp = 0.62;
    float width = max(0.0046, px * 1.15);

    float compY = mix(0.62, 0.64, fourierMorph) * spread;
    float compAmp = mix(amp, amp * mix(0.46, 0.44, fourierMorph), spread);
    vec3 light = phosphor() * waveBeam(scope, 0.5 / ROWS, uReach[0], compAmp, compY, width);

    // The partials' sum, in the look's one warm accent.
    float reconVis = fourierMorph * smoothstep(0.05, 0.35, spread);
    if (reconVis > 0.001) {
      light += vec3(1.0, 0.70, 0.30) * partialSumBeam(scope, compAmp, compY, width * 0.85) * 0.30 * reconVis;
    }

    float laneVis = smoothstep(0.0, 0.22, spread);
    if (laneVis > 0.001) {
      // A dashed divider under the composite trace.
      float sepY = mix(0.28, 0.32, fourierMorph) * spread;
      float divider = (1.0 - smoothstep(0.0, px * 1.6, abs(scope.y - sepY)))
        * smoothstep(0.2, 0.5, fract(scope.x * 18.0)) * spread;
      light += phosphor() * divider * 0.12;

      float bandAmp = mix(amp * 0.65, amp * 0.46, spread);
      float partialAmp = mix(amp * 0.55, amp * 0.42, spread);
      float laneWidth = width * mix(0.92, 0.86, fourierMorph);

      // Lanes from the top: Highs, Mids, Bass, Sub, each turning into
      // partials 3 to 0.
      float y3 = mix(0.08, -0.06, fourierMorph) * spread;
      float y2 = mix(-0.18, -0.28, fourierMorph) * spread;
      float y1 = mix(-0.44, -0.50, fourierMorph) * spread;
      float y0 = mix(-0.70, -0.72, fourierMorph) * spread;
      float l3 = laneBeam(scope, 5.5 / ROWS, uReach[5], bandAmp * 1.15, uPartials[3], partialAmp * 1.15, fourierMorph, y3, laneWidth);
      float l2 = laneBeam(scope, 4.5 / ROWS, uReach[4], bandAmp * 1.05, uPartials[2], partialAmp * 1.05, fourierMorph, y2, laneWidth);
      float l1 = laneBeam(scope, 3.5 / ROWS, uReach[3], bandAmp * 0.95, uPartials[1], partialAmp * 0.95, fourierMorph, y1, laneWidth);
      float l0 = laneBeam(scope, 2.5 / ROWS, uReach[2], bandAmp * 0.85, uPartials[0], partialAmp * 0.85, fourierMorph, y0, laneWidth);

      // One palette per look, from its phosphor's cool side to its warm side,
      // with the lowest lane in the accent.
      vec3 c3 = mix(vec3(0.26, 0.95, 0.88), vec3(0.32, 0.62, 1.0), fourierMorph);
      vec3 c2 = mix(vec3(0.24, 1.0, 0.52), vec3(0.22, 0.82, 1.0), fourierMorph);
      vec3 c1 = mix(vec3(0.62, 1.0, 0.30), vec3(0.28, 1.0, 0.86), fourierMorph);
      vec3 c0 = mix(vec3(1.0, 0.66, 0.24), vec3(1.0, 0.70, 0.30), fourierMorph);
      vec3 lanes = c3 * l3 + c2 * l2 + c1 * l1 + c0 * l0;

      // The fifth partial splits up out of the Highs as the sines take over.
      float splitVis = smoothstep(0.0, 0.35, fourierMorph);
      if (splitVis > 0.001) {
        float y4 = mix(0.08, 0.16, fourierMorph) * spread;
        float l4 = sineBeam(scope, uPartials[4], partialAmp * 1.25 * fourierMorph, y4, laneWidth);
        lanes += vec3(0.48, 0.56, 1.0) * l4 * splitVis;
      }
      light += lanes * laneVis;
    }

    gl_FragColor = vec4(light * inside, 1.0);
  }
`;

/**
 * The phosphor's afterglow: this frame's beam mixed into last frame's glow,
 * so a trace that repeats builds up and one that wanders stays faint.
 */
export const oscilloscopeGlowFragment = /* glsl */ `
  precision highp float;
  varying vec2 vUv;
  uniform sampler2D uBeam;
  uniform sampler2D uPrevious;
  uniform float uKeep;

  void main() {
    vec3 now = textureLod(uBeam, vUv, 0.0).rgb;
    vec3 before = textureLod(uPrevious, vUv, 0.0).rgb;
    gl_FragColor = vec4(mix(now, before, uKeep), 1.0);
  }
`;

/** The CRT's face: glass, graticule, bezel, the beam, and its afterglow. */
export const oscilloscopeFaceFragment = /* glsl */ `
  ${common}
  uniform sampler2D uBeam;
  uniform sampler2D uGlow;
  uniform float uAfterglow;

  void main() {
    vec2 centered = vUv * 2.0 - 1.0;
    vec2 curved = curvedAt(vUv);
    float edge = glassEdge(curved);
    float px = 2.0 / max(uResolution.y, 1.0);
    float inside = 1.0 - smoothstep(-px, px, edge);

    vec2 scope = scopeAt(curved);

    // The graticule is etched inside the glass and lit from its edge by a
    // steady, warm lamp: the look's accent, never moved by the music.
    // Distances are in pixels across each axis, so lines are even both ways.
    vec2 pixel = 2.0 / max(uResolution, vec2(1.0));
    vec2 grid = scope * vec2(5.0, 4.0);
    vec2 major2 = abs(fract(grid + 0.5) - 0.5) * vec2(0.94 / 5.0, 0.91 / 4.0) / pixel;
    float major = max(1.0 - smoothstep(0.0, 1.8, major2.x), 1.0 - smoothstep(0.0, 1.8, major2.y));
    vec2 axis2 = abs(scope) * vec2(0.94, 0.91) / pixel;
    float axes = max(1.0 - smoothstep(0.0, 2.1, axis2.x), 1.0 - smoothstep(0.0, 2.1, axis2.y));
    // Five ticks per division along the center axes, each 1% of the height.
    vec2 sub2 = abs(fract(grid * 5.0 + 0.5) - 0.5) * vec2(0.94 / 25.0, 0.91 / 20.0) / pixel;
    float tickReach = 0.01 * uResolution.y;
    float ticks = max(
      (1.0 - smoothstep(0.0, 1.3, sub2.x)) * (1.0 - smoothstep(tickReach, tickReach + 1.5, axis2.y)),
      (1.0 - smoothstep(0.0, 1.3, sub2.y)) * (1.0 - smoothstep(tickReach, tickReach + 1.5, axis2.x)));
    vec3 lamp = byLook(vec3(1.0, 0.60, 0.26), vec3(1.0, 0.62, 0.30), vec3(1.0, 0.58, 0.24));
    // Brighter toward the lamp along the bottom edge, as edge-lit glass is.
    float lampFall = 0.8 + 0.3 * smoothstep(1.0, -1.0, scope.y);
    vec3 graticule = lamp * lampFall * (major * 0.085 + max(axes * 0.11, ticks * 0.12));

    // The dark phosphor coat, a soft reflection of the room on the curved
    // glass, and the shadow the bezel throws onto its edge.
    float vignette = exp(-dot(scope * vec2(0.62, 0.70), scope * vec2(0.62, 0.70)));
    vec3 coat = phosphor() * vec3(0.018, 0.013, 0.016) * (0.45 + 0.75 * vignette);
    vec2 g = (scope - vec2(-0.48, 0.56)) * vec2(1.0, 1.7);
    vec3 reflection = vec3(0.80, 0.86, 0.95) * exp(-dot(g, g) * 1.3) * 0.035;
    float bezelShadow = 1.0 - 0.75 * exp(edge * 26.0);
    vec3 beamLight = textureLod(uBeam, vUv, 0.0).rgb;
    vec3 afterglow = textureLod(uGlow, vUv, 0.0).rgb * uAfterglow;
    vec3 screen = (coat + graticule) * bezelShadow + reflection + beamLight + afterglow;

    // The bezel: dark graphite lit from above, with a bevel that catches the
    // light along the top of the opening and the phosphor's light all round.
    float above = centered.y * 0.5 + 0.5;
    vec3 graphite = vec3(0.010, 0.011, 0.013) * (0.6 + 0.9 * above);
    float bevel = exp(-max(edge, 0.0) * 160.0) * smoothstep(-0.2, 1.0, centered.y);
    float lip = exp(-max(edge, 0.0) * 60.0);
    vec3 bezel = graphite + vec3(0.10, 0.10, 0.11) * bevel * 0.6 + phosphor() * lip * 0.012;

    vec3 light = mix(bezel, screen, inside);
    gl_FragColor = vec4(light, 1.0);
  }
`;

/** The finished picture: the face and its bloom, graded like film. */
export const oscilloscopeGradeFragment = /* glsl */ `
  precision highp float;
  varying vec2 vUv;
  uniform vec2 uResolution;
  uniform float uTime;
  uniform sampler2D uPicture;
  uniform sampler2D uBloom;
  ${filmGrade}

  void main() {
    vec3 light = textureLod(uPicture, vUv, 0.0).rgb + textureLod(uBloom, vUv, 0.0).rgb;
    vec2 c = (vUv - 0.5) * vec2(uResolution.x / max(uResolution.y, 1.0), 1.0);
    light *= 1.0 - 0.3 * smoothstep(0.45, 1.1, length(c));
    gl_FragColor = vec4(develop(light, gl_FragCoord.xy, uTime), 1.0);
    #include <colorspace_fragment>
  }
`;
