import { sceneLighting } from "./cinematicShaders";

export const synthwaveFragment = /* glsl */ `
  ${sceneLighting}
  uniform float uDrive;
  varying vec2 vUv;

  float ridge(float x, float multiplier) {
    float chord = fract(x * multiplier);
    return max(0.0, 1.0 - abs(chord * 2.0 - 1.0));
  }

  // Night blue when quiet, magenta in the middle, burning orange when loud.
  vec3 skyGlow(float level) {
    vec3 quiet = vec3(0.025, 0.045, 0.20);
    vec3 middle = vec3(0.19, 0.016, 0.10);
    vec3 loud = vec3(0.46, 0.075, 0.026);
    return level < 0.5 ? mix(quiet, middle, smoothstep(0.0, 0.5, level))
      : mix(middle, loud, smoothstep(0.5, 1.0, level));
  }

  vec3 skyZenith(float level) {
    return mix(vec3(0.002, 0.006, 0.030), vec3(0.014, 0.002, 0.020), level);
  }

  void main() {
    vec2 p = (vUv - vec2(0.5, 0.40)) * uResolution / uResolution.y;
    float pixel = 1.0 / uResolution.y;
    float sunset = exp(-abs(p.y) * 4.4 - abs(p.x) * 1.7);
    vec3 sky = skyZenith(uLoudness)
      + sunset * skyGlow(uLoudness) * (0.78 + uBeat * 0.21);
    sky += vec3(0.47, 0.44, 0.86) * dust(p - vec2(uTime * 0.004, 0.0), 137.0)
      * smoothstep(0.06, 0.33, p.y) * 0.17;

    vec2 sun = (p - vec2(0.0, 0.164)) / (0.153 + uBass * 0.015);
    float radius = length(sun);
    float cuts = smoothstep(0.085, 0.15, abs(fract(sun.y * 5.0 + 0.6) - 0.5));
    float disk = (1.0 - smoothstep(0.993, 1.007, radius))
      * mix(cuts, 1.0, smoothstep(-0.48, 0.23, sun.y));
    vec3 hot = mix(vec3(1.0, 0.031, 0.26), vec3(1.0, 0.49, 0.040), smoothstep(-0.93, 0.84, sun.y));
    sky += hot * (disk * (0.68 + uBass * 0.16) + 0.22 * exp(-radius * 1.25));

    float mountains = 0.018 + 0.045 * ridge(p.x + 0.09, 3.3)
      + 0.024 * ridge(p.x - 0.01, 11.0);
    mountains *= smoothstep(0.035, 0.35, abs(p.x));
    float silhouette = (1.0 - smoothstep(mountains - pixel, mountains + pixel, p.y));
    vec3 light = mix(sky, vec3(0.020, 0.005, 0.046) + vec3(0.22, 0.02, 0.20)
      * exp(-abs(p.y - mountains) * 70.0) * 0.22, silhouette);

    float ground = max(-p.y, 0.003);
    float depth = 0.24 / ground;
    float roadX = p.x / ground;
    float horiz = depth + uDrive;
    float railing = exp(-abs(abs(roadX) - 0.77) * 140.0);
    float road = 1.0 - smoothstep(0.72, 0.78, abs(roadX));
    float stripes = lineMask(abs(fract(roadX * 0.92 + 0.5) - 0.5), 0.012 + uHighs * 0.008);
    float distanceToBar = abs(fract(horiz + 0.5) - 0.5);
    float barAA = max(fwidth(horiz) * 0.5, 0.001);
    float bars = (1.0 - smoothstep(0.024, 0.024 + barAA, distanceToBar))
      * (1.0 - smoothstep(0.13, 0.64, barAA));
    float broken = smoothstep(0.32, 0.52, fract(horiz * 0.55));
    float center = exp(-abs(roadX) * 130.0) * broken;
    float horizonFade = smoothstep(0.007, 0.05, ground);
    vec3 neon = mix(vec3(0.25, 0.006, 0.38), vec3(0.98, 0.022, 0.43), uBeat * 0.52);
    vec3 highway = vec3(0.008, 0.004, 0.021) + neon * (1.0 - road)
      * (0.058 + max(stripes, bars) * (0.25 + uBass * 0.38));
    highway += (vec3(0.81, 0.059, 0.58) * railing + vec3(0.46, 0.52, 0.88) * center * 0.50)
      * (0.74 + uBass * 0.5);
    light = mix(light, highway, horizonFade);

    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;

export const pixelFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;

  float moon(vec2 p, vec2 origin, float radius) {
    return step(length(p - origin), radius);
  }

  void main() {
    // Quantize coordinates before all drawing so each tile is a hard-edged pixel.
    vec2 p = floor((vUv - 0.5) * uResolution / uResolution.y * 96.0);
    float time = floor(uTime * 10.0) / 10.0;
    vec3 light = vec3(0.005, 0.008, 0.029);
    light += vec3(0.009, 0.014, 0.032) * floor(clamp((p.y + 15.0) / 22.0, 0.0, 2.0));
    vec2 starCell = floor(p / 7.0);
    float starSeed = hash(starCell + vec2(17.0, 31.0));
    vec2 position = floor(vec2(hash(starCell - 7.0), hash(starCell + 13.0)) * 7.0);
    float star = step(0.72, starSeed) * step(length(mod(p, 7.0) - position), 0.1);
    light += vec3(0.53, 0.57, 0.86) * star * (0.21 + 0.20 * step(0.7, fract(time * 0.55 + starSeed)));

    float eclipse = moon(p, vec2(24.0, 24.0), 16.0 + step(0.47, uBass)) -
      moon(p, vec2(19.0, 29.0), 14.0);
    vec3 moonColor = p.y > 24.0 ? vec3(0.91, 0.43, 0.23) : vec3(0.65, 0.19, 0.32);
    light = mix(light, moonColor, max(0.0, eclipse));

    float cityBase = -24.0;
    float block = floor(p.x / 5.0);
    float blockX = mod(p.x, 5.0);
    float signal = spectrum(0.04 + 0.88 * fract(block * 0.072 + 0.5));
    float height = 4.0 + floor(hash(vec2(block, 72.0)) * 10.0 + signal * 26.0);
    float city = step(p.y, cityBase + height) * step(cityBase, p.y) * step(blockX, 3.0);
    float windowLight = step(2.5, mod(p.y + block, 4.0)) * step(1.0, blockX) * step(blockX, 2.0);
    vec3 tower = vec3(0.025, 0.035, 0.089) + vec3(0.072, 0.14, 0.19) * step(2.0, blockX);
    tower += vec3(0.26, 0.67, 0.56) * windowLight * (0.30 + signal * 0.8);
    vec3 cap = mix(vec3(0.25, 0.71, 0.63), vec3(0.93, 0.21, 0.45), step(0.49, signal));
    tower = mix(tower, cap, step(cityBase + height - 1.0, p.y));
    light = mix(light, tower, city);

    if (p.y < cityBase) {
      float stripe = step(0.5, fract((p.x - floor(time * 13.0)) / 10.0));
      float accent = step(1.0, mod(cityBase - p.y, 5.0)) * step(mod(cityBase - p.y, 5.0), 1.0);
      light = vec3(0.008, 0.014, 0.039) + (0.12 + uBeat * 0.23) * vec3(0.6, 0.08, 0.50) * stripe * accent;
    }

    vec2 ship = p - floor(vec2(sin(time * 0.74) * 37.0, 10.0 + sin(time * 1.36) * 6.0));
    float hull = step(abs(ship.y), 1.0) * step(-4.0, ship.x) * step(ship.x, 4.0);
    float nose = step(abs(ship.y), 0.0) * step(4.0, ship.x) * step(ship.x, 7.0);
    float fin = step(abs(ship.y), 3.0) * step(-5.0, ship.x) * step(ship.x, -2.0);
    light = mix(light, vec3(0.22, 0.83, 0.69), max(max(hull, nose), fin));
    float cockpit = step(abs(ship.y), 0.0) * step(-1.0, ship.x) * step(ship.x, 3.0);
    light = mix(light, vec3(0.94, 0.85, 0.58), cockpit);
    float flame = step(abs(ship.y), 0.0) * step(-7.0 - floor(uBass * 11.0), ship.x) * step(ship.x, -6.0);
    light = mix(light, vec3(0.91, 0.29, 0.20), flame);

    gl_FragColor = vec4(light, 1.0);
    #include <colorspace_fragment>
  }
`;

export const mosaicFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;

  vec2 hash2(vec2 p) {
    return vec2(hash(p), hash(p + vec2(19.19, 7.31)));
  }

  vec3 glassHue(float x) {
    vec3 hue = 0.5 + 0.5 * cos(TAU * (x + vec3(0.0, 0.33, 0.67)));
    return hue * hue;
  }

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / uResolution.y;
    p = rotate(p, uTime * 0.025);
    // The panes swell on bass, like glass flexing in its frame.
    float scale = 6.5 - uBassLevel * 0.6;
    vec2 g = p * scale;
    vec2 base = floor(g);
    vec2 local = fract(g);
    float nearest = 8.0;
    float second = 8.0;
    vec2 cell = vec2(0.0);
    vec2 toCenter = vec2(0.0);
    for (int y = -1; y <= 1; ++y) {
      for (int x = -1; x <= 1; ++x) {
        vec2 offset = vec2(float(x), float(y));
        vec2 seed = hash2(base + offset);
        vec2 point = offset + 0.5 + 0.38 * sin(uTime * (0.25 + seed * 0.35) + TAU * seed);
        vec2 d = point - local;
        float distanceToPoint = dot(d, d);
        if (distanceToPoint < nearest) {
          second = nearest;
          nearest = distanceToPoint;
          cell = base + offset;
          toCenter = d;
        } else if (distanceToPoint < second) {
          second = distanceToPoint;
        }
      }
    }
    float border = sqrt(second) - sqrt(nearest);
    float id = hash(cell);
    // Each pane is lit by one band; the scatter keeps neighbors on different bands.
    float band = fract(id * 7.13);
    float signal = spectrum(0.04 + band * 0.84);
    vec3 hue = glassHue(band * 0.55 + uLoudness * 0.4 + uTime * 0.012);
    float lit = 0.06 + pow(signal, 1.3) * 1.5;
    // Kicks flash a random handful of panes.
    float flash = step(id, uBassLevel * uBassLevel * 0.45) * uBassLevel;
    float shade = 0.65 + 0.35 * (1.0 - length(toCenter));
    vec3 light = hue * (lit + flash * 0.7) * shade;
    // A radial wave of light washes across the window with the music's loudness.
    float ripple = 0.5 + 0.5 * sin(length(p) * 9.0 - uTime * 2.2);
    light *= 0.75 + 0.5 * ripple * uLoudness;
    float aa = fwidth(border) * 1.5;
    float lead = 1.0 - smoothstep(0.035, 0.035 + aa, border);
    vec3 leadGlow = mix(uPrimary, uAccent, uBeat) * exp(-border * 30.0) * (0.03 + uBassLevel * 0.2);
    light = mix(light, vec3(0.006, 0.005, 0.01) + leadGlow, lead);
    float vignette = exp(-dot(p, p) * 0.55);
    gl_FragColor = vec4(film(light * vignette), 1.0);
    #include <colorspace_fragment>
  }
`;
