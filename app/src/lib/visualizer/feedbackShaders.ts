import { sceneLighting } from "./cinematicShaders";

const feedbackInputs = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;
  uniform sampler2D uPrevious;
  uniform float uDelta;
  uniform float uReset;
  uniform float uRunning;
  uniform float uFlux;
  uniform float uQuantize;

  vec2 screenScale() {
    return uResolution / uResolution.y;
  }

  vec3 previousLight(vec2 p) {
    vec2 uv = p / screenScale() + 0.5;
    float inside = step(0.0, uv.x) * step(0.0, uv.y) * step(uv.x, 1.0) * step(uv.y, 1.0);
    return texture2D(uPrevious, uv).rgb * (inside * (1.0 - uReset));
  }

  vec4 storeLight(vec3 light) {
    // Stochastic rounding lets very faint trails fade in 8-bit targets, too.
    float jitter = hash(gl_FragCoord.xy + vec2(uTime * 784.0, -uTime * 221.0)) - 0.5;
    return vec4(clamp(light + jitter * uQuantize / 255.0, 0.0, 1.0), 1.0);
  }
`;

export const inkFragment = /* glsl */ `
  ${feedbackInputs}

  vec2 eddy(vec2 p, vec2 center, float radius, float strength) {
    vec2 q = p - center;
    float radial = dot(q, q) / (radius * radius);
    return vec2(-q.y, q.x) * strength / (1.0 + radial);
  }

  float plume(vec2 p, vec2 source, float tilt, float width) {
    vec2 q = rotate(p - source, tilt) * vec2(1.0, 2.75);
    float strands = sin(q.y * 183.0 + 1.9 * sin(q.x * 96.0 + uTime * 1.9));
    float fold = pow(0.5 + 0.5 * strands, 2.5);
    return exp(-dot(q, q) / (width * width)) * (0.43 + 0.57 * fold);
  }

  void main() {
    vec2 p = (vUv - 0.5) * screenScale();
    float t = uTime;
    vec2 a = vec2(-0.11 + cos(t * 1.66) * 0.21, 0.06 + sin(t * 1.39) * 0.18);
    vec2 b = vec2(0.13 + sin(t * 1.57) * 0.24, -0.04 + cos(t * 1.23) * 0.20);
    vec2 c = vec2(sin(t * 1.12) * 0.22, sin(t * 1.82) * 0.15);
    vec2 flow = eddy(p, a, 0.25, 1.42 + uBass * 0.96)
      + eddy(p, b, 0.29, -1.1 - uMids * 0.54)
      + eddy(p, c, 0.15, 0.83);
    flow += eddy(p, vec2(-0.24, -0.16), 0.17, -1.6);
    flow += eddy(p, vec2(0.20, 0.14), 0.18, 1.9);
    vec2 q = p * 14.0;
    flow += vec2(sin(q.y + t * 0.79), cos(q.x - t * 0.65)) * (0.066 + uHighs * 0.035);
    flow += p * (0.08 + uBeat * 0.18);

    vec2 origin = p - flow * uDelta;
    vec3 ink = previousLight(origin) * exp(-uDelta * mix(1.25, 0.57, uRunning));
    float edge = 1.0 - smoothstep(0.44, 0.58, abs(p.y));
    float bass = max(uBass - 0.045, 0.0);
    float mids = max(uMids - 0.085, 0.0);
    float highs = max(uHighs - 0.095, 0.0);
    float punch = 1.0 + uFlux * 1.1 + uBeat * 0.4;
    vec3 copper = vec3(0.98, 0.20, 0.046);
    vec3 cyan = vec3(0.036, 0.67, 0.99);
    vec3 violet = mix(vec3(0.40, 0.09, 0.86), uPrimary, 0.19);
    vec3 pigment = copper * plume(p, a, t * 0.48, 0.073 + 0.035 * bass) * bass * 7.0 * punch
      + cyan * plume(p, b, -t * 0.36, 0.081 + 0.022 * mids) * mids * 6.4
      + violet * plume(p, c, t * 0.54, 0.085) * highs * 5.0;
    ink = mix(ink, vec3(1.0), clamp(pigment * (uRunning * uDelta), 0.0, 1.0));
    gl_FragColor = storeLight(ink * (1.0 - (1.0 - edge) * 0.18));
  }
`;

export const afterimageFragment = /* glsl */ `
  ${feedbackInputs}
  uniform sampler2D uWaveform;

  float trace(vec2 p, float offset, float signValue) {
    float x = p.x / (screenScale().x * 0.78) + 0.5;
    float edge = smoothstep(0.0, 0.14, x) * (1.0 - smoothstep(0.86, 1.0, x));
    float wave = (texture2D(uWaveform, vec2(clamp(x, 0.0, 1.0), 0.5)).r * 2.0 - 1.0);
    float distanceToTrace = p.y - wave * signValue * (0.29 + uBass * 0.15) - offset;
    float d = abs(distanceToTrace);
    float aa = max(0.92 / uResolution.y, min(fwidth(distanceToTrace) * 0.55, 0.016));
    float stroke = 1.0 - smoothstep(0.0007, 0.0007 + aa * 1.9, d);
    return edge * (stroke * 0.88 + exp(-d * 140.0) * 0.34);
  }

  void main() {
    vec2 p = (vUv - 0.5) * screenScale();
    float t = uTime;
    float yaw = (0.28 + 0.21 * sin(t * 0.51)) * uDelta;
    vec2 source = rotate(p, yaw) * exp(-uDelta * (0.39 + uBass * 0.24));
    source.x += uDelta * 0.018 * sin(source.y * 16.0 + t * 0.83);
    vec3 past = previousLight(source) * exp(-uDelta * 2.8);
    past = mix(past, past.zxy, uDelta * 0.46);

    vec2 scope = rotate(p, sin(t * 0.71) * 0.32);
    float separation = 0.034 + uBeat * 0.022;
    vec3 mint = vec3(0.075, 0.95, 0.68);
    vec3 amber = vec3(1.0, 0.28, 0.13);
    vec3 emit = mint * trace(scope, separation, 1.0)
      + amber * trace(scope, -separation, -1.0) * 0.88;
    float power = min(1.0, uRunning * (0.23 + uFlux * 0.38 + uBass * 0.48));
    // Composite by maximum to keep a centered waveform sharp at any refresh rate.
    gl_FragColor = storeLight(max(past, emit * power));
  }
`;

export const feedbackDisplayFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;
  uniform sampler2D uImage;
  uniform float uInk;

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / uResolution.y;
    vec3 image = texture2D(uImage, vUv).rgb;
    vec2 blur = 2.5 / uResolution;
    vec3 halo = texture2D(uImage, vUv + vec2(blur.x, 0.0)).rgb
      + texture2D(uImage, vUv - vec2(blur.x, 0.0)).rgb
      + texture2D(uImage, vUv + vec2(0.0, blur.y)).rgb
      + texture2D(uImage, vUv - vec2(0.0, blur.y)).rgb;
    float vignette = exp(-dot(p * vec2(0.75, 1.0), p * vec2(0.75, 1.0)) * 1.65);
    vec3 background = mix(vec3(0.0024, 0.0035, 0.0033), vec3(0.0044, 0.0032, 0.0070), uInk);
    vec3 light = BLACK * 0.38 + background * vignette;
    light += (image * mix(1.02, 1.45, uInk) + halo * mix(0.074, 0.036, uInk)) * vignette;
    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;
