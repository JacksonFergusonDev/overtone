export const screenVertex = /* glsl */ `
  varying vec2 vUv;

  void main() {
    vUv = uv;
    gl_Position = vec4(position.xy, 0.0, 1.0);
  }
`;

export const sceneLighting = /* glsl */ `
  uniform vec2 uResolution;
  uniform float uTime;
  uniform vec3 uVariants;
  uniform float uBass;
  uniform float uMids;
  uniform float uHighs;
  uniform float uKick;
  uniform float uHiHat;
  uniform float uSubBass;
  uniform float uBrightness;
  uniform float uOnset;
  uniform float uKickAge;
  uniform float uKickStrength;
  uniform float uBeat;
  uniform float uDownbeat;
  uniform float uLoudness;
  uniform float uBassLevel;
  // From the track's music map; all zero without one.
  uniform float uVocal;
  uniform float uDrums;
  uniform float uBassLine;
  uniform float uOther;
  uniform float uAnticipation;
  uniform float uRelease;
  uniform sampler2D uSpectrum;
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;

  const float TAU = 6.2831853;
  const vec3 BLACK = vec3(0.0007, 0.0010, 0.0024);

  float hash(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
  }

  vec2 rotate(vec2 p, float a) {
    float s = sin(a);
    float c = cos(a);
    return mat2(c, s, -s, c) * p;
  }

  float lineMask(float distanceToLine, float width) {
    float aa = max(fwidth(distanceToLine), 0.0001);
    return 1.0 - smoothstep(width, width + aa, abs(distanceToLine));
  }

  float spectrum(float band) {
    return texture2D(uSpectrum, vec2(band, 0.5)).r;
  }

  vec3 atmosphere(vec2 p) {
    float pool = exp(-dot(p * vec2(0.85, 1.3), p * vec2(0.85, 1.3)) * 2.0);
    return BLACK + mix(uSecondary, uPrimary, 0.25) * pool * 0.018;
  }

  float dust(vec2 p, float scale) {
    vec2 cell = floor(p * scale);
    float seed = hash(cell);
    vec2 offset = vec2(hash(cell + 13.0), hash(cell - 19.0)) * 0.66 + 0.17;
    float r = length(fract(p * scale) - offset);
    return step(0.965, seed) * (1.0 - smoothstep(0.022, 0.11, r)) * seed;
  }

  vec3 film(vec3 light) {
    // Preserve the highlight hue through the shoulder by scaling RGB together.
    float level = max(max(light.r, light.g), light.b);
    vec3 mapped = light * (1.0 - exp(-level * 1.55)) / max(level, 0.0001);
    return mix(mapped, vec3(max(max(mapped.r, mapped.g), mapped.b)),
      smoothstep(0.68, 1.0, level) * 0.30);
  }

  // Layers every screen scene shares, driven by the track's music map.
  vec3 musicStage(vec3 light, vec2 uv) {
    vec2 c = uv - 0.5;
    float r = length(c);
    // Vocals: a halo that breathes around the frame only while someone sings.
    float edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    float around = atan(c.y, c.x + 0.00001);
    float shimmer = 0.65 + 0.35 * sin(around * 3.0 + uTime * 0.7)
      * sin(around * 2.0 - uTime * 0.45);
    vec3 voice = mix(uAccent, uPrimary, 0.35) * exp(-edge * 11.0) * shimmer
      * uVocal * (0.06 + uMids * 0.05);
    // Run-up: the center lifts toward the next section.
    float lift = 1.0 + uAnticipation * (0.22 - r * 0.25);
    // Release: a flash from the center on the downbeat the drums return.
    vec3 flash = uAccent * uRelease * exp(-r * r * 6.0) * 0.10;
    return light * lift + voice + flash;
  }
`;
