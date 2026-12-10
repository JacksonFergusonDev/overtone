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
    // Looks: x sunset drive, y moonlit night drive, z ultraviolet canyon.
    float stars = 0.17 + uVariants.y * 0.35;
    sky += vec3(0.47, 0.44, 0.86) * dust(p - vec2(uTime * 0.004, 0.0), 137.0)
      * smoothstep(0.06, 0.33, p.y) * stars;

    vec2 sun = (p - vec2(0.0, 0.164)) / (0.153 + uBass * 0.015);
    float radius = length(sun);
    float cuts = smoothstep(0.085, 0.15, abs(fract(sun.y * 5.0 + 0.6) - 0.5));
    float disk = (1.0 - smoothstep(0.993, 1.007, radius))
      * mix(cuts, 1.0, smoothstep(-0.48, 0.23, sun.y));
    // The moon has no stripes and the canyon sun is wider-cut.
    disk = mix(disk, 1.0 - smoothstep(0.993, 1.007, radius), uVariants.y);
    float sunY = smoothstep(-0.93, 0.84, sun.y);
    vec3 hot = mix(vec3(1.0, 0.031, 0.26), vec3(1.0, 0.49, 0.040), sunY) * uVariants.x
      + mix(vec3(0.42, 0.52, 0.78), vec3(0.88, 0.92, 1.0), sunY) * uVariants.y * 0.55
      + mix(vec3(0.05, 0.85, 0.62), vec3(0.85, 1.0, 0.35), sunY) * uVariants.z;
    sky += hot * (disk * (0.68 + uBass * 0.16) + 0.22 * exp(-radius * 1.25));

    float mountains = 0.018 + 0.045 * ridge(p.x + 0.09, 3.3)
      + 0.024 * ridge(p.x - 0.01, 11.0);
    // Canyon walls rise tall and jagged on both sides of the road.
    float canyon = 0.03 + 0.11 * ridge(p.x * 0.8 + 0.3, 2.1) + 0.035 * ridge(p.x, 17.0);
    mountains = mix(mountains, canyon, uVariants.z);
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
    vec3 neon = mix(vec3(0.25, 0.006, 0.38), vec3(0.98, 0.022, 0.43), uBeat * 0.52) * uVariants.x
      + mix(vec3(0.02, 0.16, 0.40), vec3(0.10, 0.62, 0.98), uBeat * 0.52) * uVariants.y
      + mix(vec3(0.02, 0.30, 0.20), vec3(0.20, 0.98, 0.55), uBeat * 0.52) * uVariants.z;
    vec3 highway = vec3(0.008, 0.004, 0.021) + neon * (1.0 - road)
      * (0.058 + max(stripes, bars) * (0.25 + uBass * 0.38));
    vec3 rail = vec3(0.81, 0.059, 0.58) * uVariants.x + vec3(0.22, 0.55, 0.95) * uVariants.y
      + vec3(0.62, 0.95, 0.24) * uVariants.z;
    // Paired rail lights travel from the foreground toward the vanishing point.
    float packet = exp(-abs(depth - 0.7 - uKickAge * 15.0) * 1.8)
      * uKickStrength * exp(-uKickAge * 4.0);
    highway += rail * railing * (0.74 + uBass * 0.32 + packet * 1.8);
    highway += vec3(0.46, 0.52, 0.88) * center * (0.37 + uHiHat * 0.46);
    light = mix(light, highway, horizonFade);

    gl_FragColor = vec4(film(musicStage(light, vUv)), 1.0);
    #include <colorspace_fragment>
  }
`;

export const pixelFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;

  float moon(vec2 p, vec2 origin, float radius) {
    return step(length(p - origin), radius);
  }

  float stars(vec2 p, float time) {
    vec2 starCell = floor(p / 7.0);
    float starSeed = hash(starCell + vec2(17.0, 31.0));
    vec2 position = floor(vec2(hash(starCell - 7.0), hash(starCell + 13.0)) * 7.0);
    float star = step(0.72, starSeed) * step(length(mod(p, 7.0) - position), 0.1);
    return star * (0.21 + (0.15 + uHiHat * 0.30) * step(0.7, fract(time * 0.55 + starSeed)));
  }

  vec3 city(vec2 p, float time) {
    vec3 light = vec3(0.005, 0.008, 0.029);
    light += vec3(0.009, 0.014, 0.032) * floor(clamp((p.y + 15.0) / 22.0, 0.0, 2.0));
    light += vec3(0.53, 0.57, 0.86) * stars(p, time);

    float eclipse = moon(p, vec2(24.0, 24.0), 16.0 + step(0.47, uBass)) -
      moon(p, vec2(19.0, 29.0), 14.0);
    vec3 moonColor = p.y > 24.0 ? vec3(0.91, 0.43, 0.23) : vec3(0.65, 0.19, 0.32);
    light = mix(light, moonColor, max(0.0, eclipse));

    float cityBase = -24.0;
    float block = floor(p.x / 5.0);
    float blockX = mod(p.x, 5.0);
    float signal = spectrum(0.04 + 0.88 * fract(block * 0.072 + 0.5));
    float height = 4.0 + floor(hash(vec2(block, 72.0)) * 10.0 + signal * 26.0);
    float towers = step(p.y, cityBase + height) * step(cityBase, p.y) * step(blockX, 3.0);
    float windowLight = step(2.5, mod(p.y + block, 4.0)) * step(1.0, blockX) * step(blockX, 2.0);
    vec3 tower = vec3(0.025, 0.035, 0.089) + vec3(0.072, 0.14, 0.19) * step(2.0, blockX);
    tower += vec3(0.26, 0.67, 0.56) * windowLight * (0.30 + signal * 0.8);
    vec3 cap = mix(vec3(0.25, 0.71, 0.63), vec3(0.93, 0.21, 0.45), step(0.49, signal));
    tower = mix(tower, cap, step(cityBase + height - 1.0, p.y));
    light = mix(light, tower, towers);

    if (p.y < cityBase) {
      float stripe = step(0.5, fract((p.x - floor(time * 13.0)) / 10.0));
      float accent = step(1.0, mod(cityBase - p.y, 5.0)) * step(mod(cityBase - p.y, 5.0), 1.0);
      light = vec3(0.008, 0.014, 0.039) + (0.12 + uBeat * 0.23) * vec3(0.6, 0.08, 0.50) * stripe * accent;
    }
    return light;
  }

  vec3 desert(vec2 p, float time) {
    // Banded dusk sky, a big setting sun, and dunes that rise with the spectrum.
    float band = floor(clamp((p.y + 10.0) / 9.0, 0.0, 5.0));
    vec3 light = mix(vec3(0.55, 0.16, 0.10), vec3(0.08, 0.03, 0.14), band / 5.0);
    float sun = moon(p, vec2(-18.0, 6.0), 15.0 + step(0.47, uBass));
    float slit = step(1.0, mod(p.y - 6.0, 4.0)) + step(10.0, p.y);
    light = mix(light, mix(vec3(1.0, 0.55, 0.16), vec3(1.0, 0.82, 0.35), step(10.0, p.y)),
      sun * min(slit, 1.0));
    float horizon = -12.0;
    float far = spectrum(0.06 + 0.5 * fract(floor(p.x / 9.0) * 0.13 + 0.3));
    float ridgeFar = horizon + floor(6.0 + far * 14.0 - abs(mod(p.x, 18.0) - 9.0));
    light = mix(light, vec3(0.30, 0.09, 0.12), step(p.y, ridgeFar));
    float near = spectrum(0.1 + 0.6 * fract(floor(p.x / 6.0) * 0.21 + 0.6));
    float ridgeNear = horizon - 8.0 + floor(4.0 + near * 10.0 - abs(mod(p.x + 7.0, 12.0) - 6.0) * 0.8);
    light = mix(light, vec3(0.16, 0.05, 0.09), step(p.y, ridgeNear));
    if (p.y < horizon - 14.0) {
      float dune = step(0.5, fract((p.x * 0.5 + floor(time * 8.0) + p.y * 1.5) / 9.0));
      light = mix(vec3(0.20, 0.07, 0.07), vec3(0.32, 0.12, 0.08), dune) * (1.0 + uBeat * 0.3);
    }
    return light;
  }

  vec3 sea(vec2 p, float time) {
    vec3 light = vec3(0.004, 0.012, 0.035) + vec3(0.6, 0.7, 0.95) * stars(p, time);
    float full = moon(p, vec2(0.0, 22.0), 12.0 + step(0.47, uBass));
    light = mix(light, vec3(0.86, 0.90, 0.98), full);
    float horizon = -6.0;
    if (p.y < horizon) {
      // Rows of waves; each column's crest height follows one band.
      float row = floor((horizon - p.y) / 4.0);
      float column = floor(p.x / 3.0);
      float signal = spectrum(0.04 + 0.86 * fract(column * 0.061 + row * 0.17));
      float crest = step(mod(horizon - p.y, 4.0), 1.0 + floor(signal * 2.5))
        * step(0.5, fract((p.x + row * 5.0 + floor(time * (4.0 + row))) / 8.0));
      light = vec3(0.004, 0.02, 0.05) + vec3(0.02, 0.05, 0.10) * (row / 8.0);
      light += vec3(0.20, 0.55, 0.75) * crest * (0.35 + signal * 0.8);
      // The moon's reflection breaks into flickering pixels on the water.
      float glint = step(abs(p.x), 3.0 + row) * step(0.55, hash(vec2(row, floor(time * 6.0) + p.x)));
      light += vec3(0.75, 0.80, 0.90) * glint * (0.36 + uHiHat * 0.52);
    }
    return light;
  }

  void main() {
    // Quantize coordinates before all drawing so each tile is a hard-edged pixel.
    vec2 p = floor((vUv - 0.5) * uResolution / uResolution.y * 96.0);
    float time = floor(uTime * 10.0) / 10.0;
    vec3 light = vec3(0.0);
    if (uVariants.x > 0.0) light += uVariants.x * city(p, time);
    if (uVariants.y > 0.0) light += uVariants.y * desert(p, time);
    if (uVariants.z > 0.0) light += uVariants.z * sea(p, time);

    vec2 ship = p - floor(vec2(sin(time * 0.74) * 37.0, 10.0 + sin(time * 1.36) * 6.0));
    float hull = step(abs(ship.y), 1.0) * step(-4.0, ship.x) * step(ship.x, 4.0);
    float nose = step(abs(ship.y), 0.0) * step(4.0, ship.x) * step(ship.x, 7.0);
    float fin = step(abs(ship.y), 3.0) * step(-5.0, ship.x) * step(ship.x, -2.0);
    light = mix(light, vec3(0.22, 0.83, 0.69), max(max(hull, nose), fin));
    float cockpit = step(abs(ship.y), 0.0) * step(-1.0, ship.x) * step(ship.x, 3.0);
    light = mix(light, vec3(0.94, 0.85, 0.58), cockpit);
    float flame = step(abs(ship.y), 0.0) * step(-7.0 - floor(uBass * 4.0 + uKick * 9.0), ship.x) * step(ship.x, -6.0);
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
    return mix(vec3(0.45), hue * hue, 0.8);
  }

  // Panes from a Voronoi pattern. jitter 0 with hexRows 1 is a honeycomb.
  vec3 window(vec2 g, float jitter, float hexRows, float tint) {
    vec2 base = floor(g);
    vec2 local = fract(g);
    float nearest = 8.0;
    float second = 8.0;
    vec2 cell = vec2(0.0);
    vec2 toCenter = vec2(0.0);
    for (int y = -1; y <= 1; ++y) {
      for (int x = -1; x <= 1; ++x) {
        vec2 offset = vec2(float(x), float(y));
        vec2 id = base + offset;
        vec2 seed = hash2(id);
        vec2 point = offset + 0.5 + vec2(hexRows * 0.5 * mod(id.y, 2.0) - hexRows * 0.25, 0.0)
          + jitter * sin(uTime * (0.08 + seed * 0.1) + TAU * seed);
        vec2 d = point - local;
        float distanceToPoint = dot(d, d);
        if (distanceToPoint < nearest) {
          second = nearest;
          nearest = distanceToPoint;
          cell = id;
          toCenter = d;
        } else if (distanceToPoint < second) {
          second = distanceToPoint;
        }
      }
    }
    float border = sqrt(second) - sqrt(nearest);
    float id = hash(cell);
    // Each pane follows one band; the scatter keeps neighbors on different bands.
    float band = fract(id * 7.13);
    float signal = spectrum(0.04 + band * 0.84);
    vec3 hue = glassHue(band * 0.45 + tint + uLoudness * 0.25 + uTime * 0.006);
    float lit = 0.08 + smoothstep(0.15, 0.95, signal) * 0.55;
    // Only bass panes catch the impact. Treble panes catch a narrow highlight on the lead.
    lit += (1.0 - smoothstep(0.08, 0.30, band)) * uKick * 0.13;
    float shade = 0.72 + 0.28 * (1.0 - length(toCenter));
    vec3 light = hue * lit * shade;
    float aa = fwidth(border) * 1.5;
    float lead = 1.0 - smoothstep(0.04, 0.04 + aa, border);
    vec3 leadGlow = mix(uPrimary, uAccent, 0.3) * exp(-border * 34.0) * (0.02 + uHiHat * smoothstep(0.70, 0.92, band) * 0.22);
    return mix(light, vec3(0.006, 0.005, 0.01) + leadGlow, lead);
  }

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / uResolution.y;
    float drift = uTime * 0.012;
    vec3 light = vec3(0.0);
    if (uVariants.x > 0.0) {
      // Drifting stained glass.
      light += uVariants.x * window(rotate(p, drift) * 6.0, 0.32, 0.0, 0.0);
    }
    if (uVariants.y > 0.0) {
      // Honeycomb in amber and teal.
      vec2 g = rotate(p, -drift * 0.7) * vec2(7.0, 7.0 / 0.866);
      light += uVariants.y * window(g, 0.04, 1.0, 0.55);
    }
    if (uVariants.z > 0.0) {
      // Rose window: eight mirrored sectors around a slowly turning center.
      float sectors = 8.0;
      float angle = atan(p.y, p.x) + drift * 2.0;
      float folded = abs(mod(angle, TAU / sectors) - TAU / sectors * 0.5);
      vec2 rose = vec2(cos(folded), sin(folded)) * length(p);
      light += uVariants.z * window(rose * 7.5 + vec2(0.0, 0.5), 0.2, 0.0, 0.3);
    }
    // A slow wash of light follows the music's loudness.
    float wash = 0.5 + 0.5 * sin(length(p) * 4.0 - uTime * 0.6);
    light *= 0.85 + 0.25 * wash * uLoudness;
    float vignette = exp(-dot(p, p) * 0.55);
    gl_FragColor = vec4(film(musicStage(light * vignette, vUv)), 1.0);
    #include <colorspace_fragment>
  }
`;
