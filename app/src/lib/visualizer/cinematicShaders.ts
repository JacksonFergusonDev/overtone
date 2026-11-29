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

  vec3 disk(vec2 p, float front) {
    vec2 orbit = rotate(p, orbitTilt());
    orbit.y /= 0.37 + sin(uTime * 0.35) * 0.094 + 0.055 * uKick;
    float r = length(orbit);
    float angle = atan(orbit.y, orbit.x);
    float radius = 0.325 + 0.064 * uBass + 0.034 * uKick;
    // Fold at the ends so the spectrum remains continuous around the disk.
    float band = 0.5 + 0.5 * cos(angle - uTime * 0.08);
    float signal = spectrum(band);
    float wave = r - radius - signal * 0.165;
    float curve = lineMask(wave, 0.0013);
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
    float lobes = abs(cos(angle * 2.0)) * (0.11 + uBass * 0.058);
    float offset = radius - 0.24 - lobes - 0.069 * spectrum(abs(cos(angle)));
    float filament = lineMask(offset, 0.0012) + 0.38 * lineMask(offset - 0.028, 0.0010);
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
    gl_FragColor = vec4(film(light), 1.0);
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

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / min(uResolution.x, uResolution.y);
    float hit = uKickStrength * exp(-uKickAge * 19.0);
    // The kick sets the timing. Sustained bass adds weight beneath it.
    float shake = uKick * (0.55 + 0.45 * uBassLevel);
    float vibration = (sin(uTime * 61.0) + 0.6 * sin(uTime * 43.0 + 1.7)) * 0.625 * shake;
    p *= 1.0 - 0.024 * vibration;
    p += vec2(sin(uTime * 58.0), cos(uTime * 67.0 + 0.9)) * shake * 0.009;
    p -= vec2(sin(uTime * 0.41), cos(uTime * 0.31)) * 0.048;

    float radius = max(length(p), 0.001);
    float angle = atan(p.y, p.x + 0.00001);
    float depth = 0.94 / radius;
    float twist = angle + depth * (0.14 + 0.12 * uVariants.y)
      + uTime * 0.19 + 0.32 * sin(uTime * 0.84) * uVariants.z
      + 0.025 * vibration * sin(depth * 1.3 + angle * 3.0);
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
    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;

const terrainAtmosphere = /* glsl */ `
  vec3 terrainMoon(vec2 p, float aa) {
    vec2 moon = (p - vec2(0.27, 0.238)) / 0.074;
    float r = length(moon);
    float disk = 1.0 - smoothstep(1.0 - aa * 14.0, 1.0 + aa * 14.0, r);
    float depth = sqrt(max(0.0, 1.0 - dot(moon, moon)));
    float illumination = dot(vec3(moon, depth), vec3(0.78, 0.12, -0.60));
    float sunlit = smoothstep(-0.02, 0.09, illumination);
    float craters = 0.16 * exp(-dot(moon - vec2(0.64, 0.25), moon - vec2(0.64, 0.25)) * 28.0)
      + 0.11 * exp(-dot(moon - vec2(0.35, -0.42), moon - vec2(0.35, -0.42)) * 15.0)
      + 0.12 * exp(-dot(moon - vec2(0.24, 0.67), moon - vec2(0.24, 0.67)) * 42.0);
    vec3 silver = vec3(0.42, 0.61, 0.90);
    return silver * (disk * (0.004 + sunlit * (0.17 + max(0.0, illumination) * 0.41 - craters * 0.72))
      + 0.075 * exp(-r * 1.8) + 0.024 * exp(-r * 0.73));
  }

  vec3 terrainSun(vec2 p, float aa) {
    vec2 position = (p - vec2(0.01, 0.129)) / 0.122;
    float r = length(position);
    float edge = aa * 8.2;
    float disk = 1.0 - smoothstep(1.0 - edge, 1.0 + edge, r);
    float stripe = abs(fract((position.y + 0.12) * 5.0) - 0.5);
    float slit = smoothstep(0.10, 0.10 + aa * 42.0, stripe);
    disk *= mix(slit, 1.0, smoothstep(-0.40, 0.05, position.y));
    vec3 sun = mix(vec3(0.92, 0.055, 0.22), vec3(1.0, 0.48, 0.09),
      smoothstep(-0.85, 0.82, position.y));
    return sun * (disk * (0.62 + uBass * 0.12) + 0.15 * exp(-r * 1.45));
  }

  vec3 terrainAurora(vec2 p) {
    vec3 light = vec3(0.0);
    for (int band = 0; band < 3; ++band) {
      float layer = float(band);
      float x = p.x + layer * 0.12;
      float curve = 0.255 + layer * 0.052 + 0.042 * sin(x * 6.8 + layer * 0.94 + uTime * 0.29)
        + 0.029 * cos(x * 12.4 + layer - uTime * 0.16);
      float y = p.y - curve;
      float threads = 0.46 + 0.54 * pow(0.5 + 0.5 * sin(x * 112.0 + sin(x * 12.0) * 4.0), 2.0);
      float ribbon = exp(-abs(y) * mix(43.0, 13.0, smoothstep(-0.015, 0.04, y)));
      vec3 tint = mix(vec3(0.018, 0.58, 0.30), vec3(0.24, 0.12, 0.65), smoothstep(0.0, 0.105, y));
      light += tint * ribbon * threads * exp(-abs(x) * 1.75) * (0.26 + uHighs * 0.14);
    }
    return light;
  }

  vec3 terrainSky(vec2 uv) {
    vec2 p = (uv - vec2(0.5, 0.55)) * uResolution / uResolution.y;
    float horizon = exp(-abs(p.y) * 14.0) * exp(-p.x * p.x * 1.15);
    float air = exp(-dot(p * vec2(1.2, 3.2), p * vec2(1.2, 3.2)));
    vec3 light = atmosphere(p) + uSecondary * air * 0.048;
    light += mix(uPrimary, vec3(0.8, 0.23, 0.14), 0.3) * horizon * (0.066 + uBeat * 0.035);
    light += vec3(0.75, 0.18, 0.08) * horizon * uVariants.y * 0.22;
    light += vec3(0.13, 0.42, 0.23) * air * uVariants.z * 0.10;
    light += uAccent * dust(p, 98.0) * smoothstep(-0.04, 0.4, p.y) * 0.13;
    if (p.y > -0.055) {
      float aa = 1.0 / uResolution.y;
      if (uVariants.x > 0.0) light += terrainMoon(p, aa) * uVariants.x;
      if (uVariants.y > 0.0) light += terrainSun(p, aa) * uVariants.y;
      if (uVariants.z > 0.0) light += terrainAurora(p) * uVariants.z;
    }
    return light;
  }
`;

export const terrainSkyFragment = /* glsl */ `
  ${sceneLighting}
  ${terrainAtmosphere}
  varying vec2 vUv;

  void main() {
    gl_FragColor = vec4(film(terrainSky(vUv)), 1.0);
    #include <colorspace_fragment>
  }
`;

export const terrainVertex = /* glsl */ `
  uniform sampler2D uHistory;
  uniform vec3 uVariants;
  uniform float uHead;
  uniform float uScroll;
  uniform float uRows;
  uniform float uBins;
  uniform float uLength;

  varying vec2 vGrid;
  varying float vEnergy;
  varying vec3 vView;

  // Group four cubic B-spline weights into two linear texture reads.
  vec4 spline(float sampleIndex) {
    float cell = floor(sampleIndex);
    float t = fract(sampleIndex);
    float t2 = t * t;
    float t3 = t2 * t;
    float inv = 1.0 - t;
    vec4 w = vec4(inv * inv * inv, 3.0 * t3 - 6.0 * t2 + 4.0,
      -3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0, t3) / 6.0;
    float left = w.x + w.y;
    float right = w.z + w.w;
    return vec4(cell - 1.0 + w.y / left, cell + 1.0 + w.w / right, left, right);
  }

  void main() {
    float age = uv.y * (uRows - 1.0);
    float mirrored = abs(uv.x * 2.0 - 1.0);
    float band = mix(uv.x, mirrored, uVariants.y * 0.78);
    vec4 along = spline(band * (uBins - 1.0));
    vec4 across = spline(age);
    vec2 x = (along.xy + 0.5) / uBins;
    // Bound the history kernels so the oldest row is never blended into the newest.
    // At the endpoints read inward, repeating the boundary texel.
    vec2 ages = clamp(across.xy, 0.0, uRows - 1.0);
    vec2 y = (uHead - ages + 0.5) / uRows;
    float nearEnergy = texture2D(uHistory, vec2(x.x, y.x)).r * along.z
      + texture2D(uHistory, vec2(x.y, y.x)).r * along.w;
    float farEnergy = texture2D(uHistory, vec2(x.x, y.y)).r * along.z
      + texture2D(uHistory, vec2(x.y, y.y)).r * along.w;
    float energy = nearEnergy * across.z + farEnergy * across.w;
    float border = smoothstep(0.0, 0.16, uv.x) * smoothstep(0.0, 0.16, 1.0 - uv.x);
    float shape = 0.18 * sin(uv.x * 25.0 + (age - uScroll) * 0.18)
      + 0.12 * cos(uv.x * 37.0 - (age - uScroll) * 0.1);
    vec3 surface = position;
    float canyon = 1.6 * smoothstep(0.11, 0.62, mirrored) - 0.62
      + 0.24 * sin(age * 0.15 + uv.x * 14.0);
    float dunes = 0.69 * sin(age * 0.28 + uv.x * 19.0) +
      0.36 * cos(age * 0.14 - uv.x * 28.0);
    surface.z = border * (shape + energy * (4.8 - 1.85 * uVariants.z)
      + canyon * uVariants.y + dunes * uVariants.z);
    surface.y += uScroll * (uLength / (uRows - 1.0));
    vec4 view = modelViewMatrix * vec4(surface, 1.0);
    vGrid = vec2(uv.x * 24.0, surface.y * 1.1);
    vEnergy = energy;
    vView = view.xyz;
    gl_Position = projectionMatrix * view;
  }
`;

export const terrainFragment = /* glsl */ `
  ${sceneLighting}
  ${terrainAtmosphere}
  varying vec2 vGrid;
  varying float vEnergy;
  varying vec3 vView;

  float gridLine(float coordinate, float width) {
    float distanceToLine = abs(fract(coordinate + 0.5) - 0.5);
    float aa = max(fwidth(coordinate) * 0.5, 0.001);
    return (1.0 - smoothstep(max(0.0, width - aa), width + aa, distanceToLine))
      * min(1.0, width / aa);
  }

  void main() {
    float contours = gridLine(vGrid.y, 0.027);
    float meridians = gridLine(vGrid.x, 0.017);
    float depth = -vView.z;
    float falloff = exp(-depth * 0.034);
    vec3 normal = normalize(cross(dFdx(vView), dFdy(vView)));
    float slopeLight = clamp(dot(normal, normalize(vec3(-0.45, 0.65, 0.35))), 0.0, 1.0);
    float gridDetail = 1.0 - smoothstep(0.18, 0.58, fwidth(vGrid.y));
    float elevation = smoothstep(0.02, 0.73, vEnergy);
    vec3 tint = mix(uSecondary, uPrimary, elevation) * uVariants.x
      + mix(vec3(0.40, 0.05, 0.11), vec3(1.0, 0.43, 0.13), elevation) * uVariants.y
      + mix(vec3(0.06, 0.23, 0.38), vec3(0.24, 0.93, 0.36), elevation) * uVariants.z;
    vec3 light = BLACK + tint * falloff * (0.025 + 0.019 * slopeLight + vEnergy * 0.13);
    light += tint * falloff * gridDetail * meridians * 0.044;
    light += mix(tint, uAccent, vEnergy * 0.65) * falloff * gridDetail * contours
      * (0.11 + vEnergy * 0.8);
    // Catch the light on exposed ridge crests while the recorded terrain scrolls.
    light += uAccent * falloff * gridDetail * contours * elevation * slopeLight * uHiHat * 0.38;
    float haze = smoothstep(15.0, 37.0, depth);
    float border = smoothstep(0.0, 2.6, min(vGrid.x, 24.0 - vGrid.x));
    vec3 sky = terrainSky(gl_FragCoord.xy / uResolution);
    gl_FragColor = vec4(film(mix(sky, light, (1.0 - haze) * border)), 1.0);
    #include <colorspace_fragment>
  }
`;

export const attractorBackdropFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / uResolution.y;
    vec2 halo = rotate(p + vec2(0.11, -0.07), 0.47) * vec2(1.4, 2.15);
    float air = exp(-dot(halo, halo) * 4.0);
    vec3 light = BLACK * 0.66 + vec3(0.066, 0.025, 0.023) * air * 0.22;
    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;
