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
    return vec2(-q.y, q.x) * strength / (1.0 + radial * radial);
  }

  float plume(vec2 p, vec2 source, float tilt, float width) {
    vec2 q = rotate(p - source, tilt) * vec2(1.0, 2.2);
    float strands = sin(q.y * 150.0 + 1.9 * sin(q.x * 80.0 + uTime * 2.3));
    float fold = pow(0.5 + 0.5 * strands, 2.0);
    return exp(-dot(q, q) / (width * width)) * (0.45 + 0.55 * fold);
  }

  vec3 pigmentHue(float x) {
    vec3 hue = 0.5 + 0.5 * cos(TAU * (x + vec3(0.0, 0.33, 0.67)));
    return hue * hue * 1.15;
  }

  // Where the current kick lands: it jumps to a new spot every two seconds.
  vec2 burstCenter(vec2 extent) {
    float slot = floor(uTime * 0.5);
    return (vec2(hash(vec2(slot, 3.1)), hash(vec2(7.7, slot))) - 0.5) * extent * 0.7;
  }

  void main() {
    vec2 extent = screenScale();
    vec2 p = (vUv - 0.5) * extent;
    float t = uTime;
    float drive = 0.7 + uLoudness * 1.1;
    float kick = pow(smoothstep(0.3, 1.0, uBassLevel), 1.6);

    // Four large eddies roam the whole frame, so ink reaches every corner.
    vec2 flow = vec2(0.0);
    for (int i = 0; i < 4; ++i) {
      float k = float(i);
      vec2 center = vec2(sin(t * (0.23 + k * 0.05) + k * 1.7) * 0.46 * extent.x,
        cos(t * (0.19 + k * 0.04) + k * 2.3) * 0.42);
      float spin = (mod(k, 2.0) < 1.0 ? 1.0 : -1.0) * (1.3 + k * 0.25);
      flow += eddy(p, center, 0.26 + k * 0.04, spin * drive);
    }
    vec2 q = p * 5.0;
    flow += vec2(sin(q.y * 1.3 + t * 0.9), cos(q.x * 1.1 - t * 0.7)) * 0.16 * drive;
    q = p * 17.0;
    flow += vec2(sin(q.y - t * 1.7), cos(q.x + t * 1.3)) * (0.035 + uHighs * 0.09);
    // Each kick blasts the ink outward from its landing spot.
    vec2 fromBurst = p - burstCenter(extent);
    float burstDistance = length(fromBurst) + 0.001;
    flow += fromBurst / burstDistance * kick * 1.5 * exp(-burstDistance * 3.0);

    vec2 origin = p - flow * uDelta;
    vec3 ink = previousLight(origin) * exp(-uDelta * mix(1.2, 0.34, uRunning));

    // Six emitters spread across the frame, each painting one part of the spectrum.
    float punch = 1.0 + uFlux * 1.2 + uBeat * 0.5;
    float shift = uLoudness * 0.35 + t * 0.015;
    vec3 paint = vec3(0.0);
    float amount = 0.0;
    for (int i = 0; i < 6; ++i) {
      float k = float(i);
      float band = (k + 0.5) / 6.0;
      float energy = max(spectrum(0.04 + band * 0.84) - 0.22, 0.0);
      vec2 source = vec2(sin(t * (0.17 + k * 0.031) + k * 2.1) * 0.43 * extent.x,
        cos(t * (0.21 + k * 0.027) + k * 1.3) * 0.40);
      float drop = plume(p, source, t * 0.4 + k, 0.05 + energy * 0.12)
        * energy * 10.0 * punch;
      paint += pigmentHue(band * 0.62 + shift) * drop;
      amount += drop;
    }
    // A ring of fresh pigment rides out from each kick.
    float ring = exp(-abs(burstDistance - 0.03 - (1.0 - kick) * 0.12) * 70.0) * kick * 7.0;
    paint += pigmentHue(shift + 0.5) * ring;
    amount += ring;

    // New ink replaces what is beneath it, so colors stay saturated.
    float cover = clamp((1.0 - exp(-amount * uDelta * 2.2)) * uRunning, 0.0, 1.0);
    vec3 fresh = paint / max(amount, 0.0001);
    gl_FragColor = storeLight(mix(ink, fresh, cover));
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
    // Ink fills the frame, so it gets a much gentler vignette.
    float vignette = exp(-dot(p * vec2(0.75, 1.0), p * vec2(0.75, 1.0)) * mix(1.65, 0.38, uInk));
    vec3 background = mix(vec3(0.0024, 0.0035, 0.0033), vec3(0.0044, 0.0032, 0.0070), uInk);
    vec3 light = BLACK * 0.38 + background * vignette;
    light += (image * mix(1.02, 0.95, uInk) + halo * mix(0.074, 0.06, uInk)) * vignette;
    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;
