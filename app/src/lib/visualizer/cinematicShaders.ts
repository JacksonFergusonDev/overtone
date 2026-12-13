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
  uniform float uTravel;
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

export const tunnelFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;

  float fold(float angle, float sides) {
    return (fract(angle * sides / TAU + 0.5) - 0.5) * TAU / sides;
  }

  float railMask(float angle, float sides, float width) {
    // Use a continuous derivative so the angular fold cannot create stray rails.
    float phase = sin(angle * sides * 0.5);
    float aa = clamp(fwidth(phase) * 2.0 / sides, 0.0001, 0.05);
    return 1.0 - smoothstep(width, width + aa, abs(fold(angle, sides)));
  }

  vec3 sampleTunnel(vec2 p, float hit) {
    float radius = max(length(p), 0.001);
    float angle = atan(p.y, p.x + 0.00001);
    float depth = 0.94 / radius;
    float twist = angle + depth * (0.14 + 0.12 * uVariants.y)
      + uTime * 0.19 + 0.32 * sin(uTime * 0.84) * uVariants.z;
    float square = fold(twist, 4.0);
    float hex = fold(twist, 6.0);
    float oct = fold(twist, 8.0);
    float facet = dot(vec3(cos(oct), cos(square), mix(1.0, cos(hex), 0.62)), uVariants);
    depth /= facet;
    float shock = exp(-abs(depth - 1.6 - uKickAge * 30.0) * 1.2) * uKickStrength * exp(-uKickAge * 7.0);
    float repeatRate = dot(vec3(0.68, 0.48, 0.98), uVariants);
    float grid = depth * repeatRate + uTravel;
    float station = fract(grid);
    float rib = min(station, 1.0 - station);
    float signal = spectrum(0.07 + 0.78 * (0.5 + 0.5 * cos(twist + depth * 0.15)));
    float visibility = (1.0 - smoothstep(8.0, 19.0, depth))
      * (1.0 - smoothstep(0.14, 0.55, fwidth(grid)));
    float ribWidth = 0.009 + signal * 0.022 + shock * 0.027;
    float ribs = 1.0 - smoothstep(ribWidth, ribWidth + max(0.0001, fwidth(grid) * 0.68), rib);
    float rails = dot(vec3(railMask(twist, 8.0, 0.008),
      railMask(twist, 4.0, 0.012), railMask(twist, 6.0, 0.009)), uVariants);
    float ledShape = mix(abs(sin(twist * 4.0)), abs(sin(twist * 12.0 + grid * 0.35)), uVariants.z);
    float led = lineMask(station - (0.23 + 0.16 * uVariants.y), 0.023) * smoothstep(0.68, 0.91, ledShape);
    float chase = pow(0.5 + 0.5 * cos(twist * 3.0 + grid * 1.9 + uTime * 4.6), 3.0);
    float panel = 0.5 + 0.5 * sin(twist * 4.0 - grid * 1.8);
    vec3 cold = mix(vec3(0.028, 0.46, 1.0), vec3(0.11, 0.92, 0.49), uVariants.y);
    vec3 hot = mix(vec3(0.98, 0.024, 0.38), vec3(0.98, 0.35, 0.07), uVariants.z);
    vec3 tint = mix(cold, hot, clamp(chase * 0.68 + panel * 0.25, 0.0, 1.0));
    tint = mix(tint, uPrimary, 0.17);
    vec3 light = BLACK + tint * exp(-radius * 9.0) * 0.16;
    light += tint * visibility * (0.008 + 0.014 * panel + exp(-rib * 19.0) * (0.08 + shock * 0.29));
    light += mix(tint, uAccent, 0.24) * visibility * ribs * (0.19 + signal * 0.53 + shock * 0.92);
    light += cold * visibility * rails * (0.10 + signal * 0.18 + hit * 0.42);
    light += hot * visibility * led * (0.11 + chase * 0.34 + uHiHat * 0.50 + uHighs * 0.12);
    light += vec3(0.32, 0.40, 0.66) * exp(-radius * 39.0) * (0.10 + shock);
    return light;
  }

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / min(uResolution.x, uResolution.y);
    p -= vec2(sin(uTime * 0.41), cos(uTime * 0.31)) * 0.048;
    float hit = uKickStrength * exp(-uKickAge * 19.0);

    // Sustained sub-bass and kicks blur edges like a subwoofer vibrating the room.
    float rumble = clamp(uSubBass * 0.55 + uKick * 0.45, 0.0, 1.0)
      * (0.45 + 0.55 * uBassLevel);
    float spread = rumble * 0.0075;
    vec3 light;
    if (spread < 0.0004) {
      light = sampleTunnel(p, hit);
    } else {
      float vibAngle = 1.35 + sin(uTime * 29.0) * 0.45;
      vec2 v = vec2(cos(vibAngle), sin(vibAngle)) * spread;
      vec2 vPerp = vec2(-v.y, v.x) * 0.32;
      float pulse = rumble * 0.010;
      light = sampleTunnel(p, hit) * 0.26
        + sampleTunnel(p * (1.0 + pulse * 0.5) + v * 0.55 + vPerp * 0.4, hit) * 0.20
        + sampleTunnel(p * (1.0 - pulse * 0.5) - v * 0.55 - vPerp * 0.4, hit) * 0.20
        + sampleTunnel(p * (1.0 + pulse) + v - vPerp * 0.25, hit) * 0.17
        + sampleTunnel(p * (1.0 - pulse) - v + vPerp * 0.25, hit) * 0.17;
    }
    gl_FragColor = vec4(film(musicStage(light, vUv)), 1.0);
    #include <colorspace_fragment>
  }
`;
