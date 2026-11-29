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
  uniform float uTravel;
  uniform float uBass;
  uniform float uMids;
  uniform float uHighs;
  uniform float uBeat;
  uniform float uDownbeat;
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

  vec3 plasma(vec3 n) {
    n.xz = rotate(n.xz, uTime * 0.09);
    float warp = sin(n.y * 7.0 + n.z * 4.0 - uTime * 0.32)
               + sin(n.z * 9.0 - n.x * 6.0 + uTime * 0.17) * 0.48;
    float field = sin(n.x * 13.0 + n.y * 8.0 + n.z * 5.0 + warp * (2.5 + uMids));
    float threads = exp(-abs(field) * 17.0) * (1.0 - smoothstep(0.14, 0.62, fwidth(field)));
    float haze = exp(-abs(field) * 3.2);
    float light = dot(n, normalize(vec3(-0.5, 0.75, 0.65)));
    float charge = spectrum(0.12 + 0.64 * (n.y * 0.5 + 0.5));
    vec3 tint = mix(uSecondary, uPrimary, smoothstep(-0.65, 0.95, light + charge * 0.26));
    return tint * (0.020 + haze * (0.10 + charge * 0.13))
      + mix(tint, uAccent, 0.38) * threads * (0.24 + uMids * 0.18 + charge * 0.4)
        * (0.58 + max(light, 0.0) * 0.42);
  }

  vec3 disk(vec2 p, float front) {
    vec2 orbit = rotate(p, 0.34 + sin(uTime * 0.18) * 0.12);
    orbit.y /= 0.37 + sin(uTime * 0.22) * 0.06;
    float r = length(orbit);
    float angle = atan(orbit.y, orbit.x);
    float radius = 0.34 + 0.018 * uBass;
    // Fold at the ends so the spectrum remains continuous around the disk.
    float band = 0.5 + 0.5 * cos(angle - uTime * 0.08);
    float signal = spectrum(band);
    float wave = r - radius - signal * 0.095;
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
      + uAccent * (pulse * 0.15 + flecks * (0.27 + uHighs * 0.4));
    return light * mix(0.72, 1.0, front);
  }

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / min(uResolution.x, uResolution.y);
    float r = length(p);
    float radius = 0.225 + uBass * 0.014 + uBeat * 0.007;
    float surface = r / radius;
    float limb = exp(-abs(surface - 1.0) * 13.0);
    float visible = 1.0 - smoothstep(radius - fwidth(r), radius + fwidth(r), r);
    float front = step(0.0, -rotate(p, 0.34 + sin(uTime * 0.18) * 0.12).y);

    vec3 light = atmosphere(p);
    light += mix(uSecondary, uPrimary, 0.28) * exp(-r * r * 11.0) * 0.047;
    light += vec3(0.48, 0.64, 0.89) *
      (dust(p, 132.0) * 0.18 + dust(p + vec2(1.9, 0.3), 73.0) * 0.36)
      * (0.55 + uHighs * 0.34);
    vec3 orbitalLight = disk(p, front);
    light += orbitalLight;
    vec3 normal = vec3(p / radius, sqrt(max(0.0, 1.0 - surface * surface)));
    vec3 core = plasma(normal) + mix(uSecondary, uPrimary, 0.55) *
      (limb * 0.23 + exp(-r * r * 22.0) * 0.038);
    light = mix(light, core, visible);
    // The foreground half of the disk remains visible as it crosses the core.
    light += orbitalLight * front * visible;
    light += mix(uPrimary, uAccent, 0.30) * limb * (0.15 + uBeat * 0.10);

    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;

export const tunnelFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / min(uResolution.x, uResolution.y);
    p -= vec2(sin(uTime * 0.27), cos(uTime * 0.24)) * 0.055;
    float radius = max(length(p), 0.001);
    float angle = atan(p.y, p.x);
    float depth = 0.94 / radius;
    float twist = angle + depth * 0.17 + uTime * 0.13;
    float facet = cos((fract(twist * 8.0 / TAU + 0.5) - 0.5) * TAU / 8.0);
    depth /= facet;
    float travel = depth + uTravel;
    float lane = twist * 8.0 / TAU;
    float station = fract(travel * 0.66);
    float rib = min(station, 1.0 - station);
    float rail = abs(fract(lane) - 0.5);
    float panel = hash(vec2(floor(travel * 0.66), mod(floor(lane), 8.0)));
    float signal = spectrum(0.04 + 0.83 * (0.5 + 0.5 * cos(angle + depth * 0.11)));
    // Fade the subpixel geometry into depth instead of aliasing at the vanishing point.
    float visibility = (1.0 - smoothstep(7.0, 20.0, depth))
      * (1.0 - smoothstep(0.12, 0.54, fwidth(travel * 0.66)));
    float bevel = exp(-rib * 23.0);
    float ribLight = lineMask(rib, 0.005 + signal * 0.010);
    float railLight = lineMask(rail, 0.004 + uHighs * 0.005);
    float railing = exp(-rail * 21.0);
    float inset = smoothstep(0.05, 0.25, rib) * smoothstep(0.03, 0.14, rail);
    float markers = lineMask(station - 0.16, 0.009)
      * (smoothstep(0.32, 0.35, rail) - smoothstep(0.40, 0.43, rail));
    float chase = exp(-abs(fract(travel * 0.12 - 0.35) - 0.5) * 16.0);
    vec3 warm = mix(vec3(0.92, 0.31, 0.11), uAccent, 0.24);
    vec3 cool = mix(uSecondary, uPrimary, 0.54 + signal * 0.26);
    float reflected = 0.5 + 0.5 * cos(twist - 0.7);
    vec3 light = BLACK + cool * exp(-radius * 10.0) * 0.15;
    light += cool * visibility * (0.002 + panel * 0.007 + inset * 0.009 * reflected);
    light += mix(cool, warm, reflected * 0.67) * visibility * (bevel * 0.09 + railing * 0.028);
    light += mix(cool, uAccent, 0.28) * visibility * ribLight *
      (0.17 + signal * 0.28 + chase * uDownbeat * 0.46);
    light += cool * visibility * railLight * (0.08 + uBass * 0.21);
    light += warm * visibility * markers * (0.13 + panel * 0.20 + uHighs * 0.35);
    light += uAccent * exp(-radius * 36.0) * (0.065 + uBeat * 0.12);

    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;

const terrainAtmosphere = /* glsl */ `
  vec3 terrainSky(vec2 uv) {
    vec2 p = (uv - vec2(0.5, 0.55)) * uResolution / uResolution.y;
    float horizon = exp(-abs(p.y) * 14.0) * exp(-p.x * p.x * 1.15);
    float air = exp(-dot(p * vec2(1.2, 3.2), p * vec2(1.2, 3.2)));
    vec3 light = atmosphere(p) + uSecondary * air * 0.048;
    light += mix(uPrimary, vec3(0.8, 0.23, 0.14), 0.3) * horizon * (0.066 + uBeat * 0.035);
    light += uAccent * dust(p, 98.0) * smoothstep(-0.04, 0.4, p.y) * 0.13;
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
    vec4 along = spline(uv.x * (uBins - 1.0));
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
    surface.z = border * (shape + energy * 4.8);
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
    vec3 tint = mix(uSecondary, uPrimary, smoothstep(0.02, 0.73, vEnergy));
    vec3 light = BLACK + tint * falloff * (0.025 + 0.019 * slopeLight + vEnergy * 0.13);
    light += tint * falloff * gridDetail * meridians * 0.044;
    light += mix(tint, uAccent, vEnergy * 0.65) * falloff * gridDetail * contours
      * (0.11 + vEnergy * 0.8);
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
