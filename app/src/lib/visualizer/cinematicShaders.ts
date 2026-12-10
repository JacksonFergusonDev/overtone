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

export const coreFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;

  vec3 plasma(vec3 n, float magnetic) {
    n.xz = rotate(n.xz, uTime * 0.09);
    float warp = sin(n.y * 7.0 + n.z * 4.0 - uTime * 0.32)
               + sin(n.z * 9.0 - n.x * 6.0 + uTime * 0.17) * 0.48;
    float field = sin(n.x * 13.0 + n.y * 8.0 + n.z * 5.0 + warp * (2.5 + 2.1 * uMids + 1.1 * uBass));
    float loops = sin(8.0 * atan(n.y, n.x + 0.00001) + 14.0 * n.z + warp * 1.8);
    field = mix(field, loops, magnetic);
    float threads = exp(-abs(field) * 17.0) * (1.0 - smoothstep(0.14, 0.62, fwidth(field)));
    float haze = exp(-abs(field) * 3.2);
    float light = dot(n, normalize(vec3(-0.5, 0.75, 0.65)));
    float charge = spectrum(0.12 + 0.64 * (n.y * 0.5 + 0.5));
    vec3 tint = mix(uSecondary, uPrimary, smoothstep(-0.65, 0.95, light + charge * 0.26));
    tint = mix(tint, mix(vec3(0.43, 0.032, 0.40), vec3(1.0, 0.28, 0.10), clamp(charge + 0.25, 0.0, 1.0)), magnetic);
    return tint * (0.020 + haze * (0.10 + charge * 0.13))
      + mix(tint, uAccent, 0.38) * threads * (0.24 + uMids * 0.18 + charge * 0.4)
        * (0.58 + max(light, 0.0) * 0.42);
  }

  float orbitTilt() {
    return 0.34 + sin(uTime * 0.36) * (0.21 + 0.15 * uBass);
  }

  float smoothSpectrum(float band) {
    float s = 0.014;
    return spectrum(band) * 0.24
      + (spectrum(clamp(band - s, 0.0, 1.0)) + spectrum(clamp(band + s, 0.0, 1.0))) * 0.20
      + (spectrum(clamp(band - 2.0 * s, 0.0, 1.0)) + spectrum(clamp(band + 2.0 * s, 0.0, 1.0))) * 0.12
      + (spectrum(clamp(band - 3.0 * s, 0.0, 1.0)) + spectrum(clamp(band + 3.0 * s, 0.0, 1.0))) * 0.06;
  }

  float softLine(float distanceToLine, float width) {
    float aa = max(fwidth(distanceToLine), 0.0005);
    return 1.0 - smoothstep(width * 0.5, width + aa * 1.4, abs(distanceToLine));
  }

  vec3 disk(vec2 p, float front) {
    vec2 orbit = rotate(p, orbitTilt());
    orbit.y /= 0.37 + sin(uTime * 0.35) * 0.094 + 0.055 * uKick;
    float r = length(orbit);
    float angle = atan(orbit.y, orbit.x);
    float radius = 0.325 + 0.064 * uBass + 0.034 * uKick;
    // Fold at the ends so the spectrum remains continuous around the disk.
    float band = 0.5 + 0.5 * cos(angle - uTime * 0.08);
    float signal = smoothSpectrum(band);
    float wave = r - radius - signal * 0.165;
    float curve = softLine(wave, 0.0022);
    float gas = exp(-abs(wave) * 34.0);
    float arcs = pow(0.5 + 0.5 * cos(angle * 3.0 + uTime * 0.42 + signal * 1.8), 3.0);
    float pulse = uDownbeat * exp(-abs(r - radius - (1.0 - uDownbeat) * 0.17) * 78.0);
    float flecks = dust(orbit + vec2(uTime * 0.006, 0.0), 175.0)
      * exp(-abs(wave) * 36.0);
    vec3 copper = vec3(0.92, 0.29, 0.075);
    vec3 tint = mix(mix(uSecondary, uPrimary, 0.36), copper, 0.22 + arcs * 0.50);
    vec3 light = tint * gas * (0.035 + arcs * 0.13)
      + mix(tint, uAccent, 0.24) * curve * (0.13 + arcs * 0.24 + signal * 0.40)
      + uAccent * (pulse * 0.15 + flecks * (0.21 + uHiHat * 0.62));
    return light * mix(0.72, 1.0, front);
  }

  vec3 orb(vec2 p, float magnetic) {
    float r = length(p);
    float radius = 0.219 + uBass * 0.053 + uKick * 0.031;
    float surface = r / radius;
    float limb = exp(-abs(surface - 1.0) * 13.0);
    float visible = 1.0 - smoothstep(radius - fwidth(r), radius + fwidth(r), r);
    float front = step(0.0, -rotate(p, orbitTilt()).y);
    vec3 normal = vec3(p / radius, sqrt(max(0.0, 1.0 - surface * surface)));
    vec3 rim = mix(mix(uSecondary, uPrimary, 0.55), vec3(0.97, 0.15, 0.18), magnetic);
    vec3 orbital = disk(p, front);
    vec3 light = orbital * (1.0 - (1.0 - front) * visible);
    light += plasma(normal, magnetic) * visible;
    light += rim * (limb * (0.31 + uBeat * 0.10) + exp(-r * r * 19.0) * 0.05);
    return light;
  }

  vec3 magneticCore(vec2 p) {
    vec2 field = rotate(p, -0.75 + uTime * 0.08);
    float angle = atan(field.y, field.x + 0.00001);
    float radius = length(field);
    float lobes = (0.5 + 0.5 * cos(angle * 4.0)) * (0.11 + uBass * 0.058);
    float offset = radius - 0.24 - lobes - 0.069 * smoothSpectrum(0.5 + 0.5 * cos(angle * 2.0));
    float filament = softLine(offset, 0.0018) + 0.38 * softLine(offset - 0.028, 0.0014);
    vec3 corona = mix(vec3(0.87, 0.10, 0.21), vec3(1.0, 0.59, 0.22), abs(sin(angle * 2.0)));
    return orb(p, 1.0) + corona * (filament * (0.22 + uHighs * 0.25) + exp(-abs(offset) * 36.0) * 0.11);
  }

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / min(uResolution.x, uResolution.y);
    vec3 light = atmosphere(p);
    light += vec3(0.48, 0.64, 0.89) *
      (dust(p, 132.0) * 0.18 + dust(p + vec2(1.9, 0.3), 73.0) * 0.36)
      * (0.55 + uHighs * 0.34);
    if (uVariants.x > 0.0) light += uVariants.x * orb(p, 0.0);
    if (uVariants.y > 0.0) light += uVariants.y * magneticCore(p);
    if (uVariants.z > 0.0) {
      vec2 axis = rotate(vec2(0.168 + uBass * 0.060, 0.0), uTime * 0.23);
      light += uVariants.z * (orb((p - axis) * 1.88, 0.0) * 0.89
        + orb(rotate((p + axis) * 2.15, 1.28), 1.0) * 0.74);
    }
    gl_FragColor = vec4(film(musicStage(light, vUv)), 1.0);
    #include <colorspace_fragment>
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
