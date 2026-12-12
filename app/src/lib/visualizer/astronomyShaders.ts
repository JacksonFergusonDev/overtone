import { sceneLighting } from "./cinematicShaders";

export const deepSky = /* glsl */ `
  vec3 starfield(vec2 p) {
    float glow = exp(-dot(p * vec2(1.1, 1.65), p * vec2(1.1, 1.65)) * 4.0);
    float stars = dust(p, 150.0) * 0.20 + dust(p + vec2(0.33, 1.73), 72.0) * 0.28;
    return BLACK * 0.55 + vec3(0.014, 0.022, 0.044) * glow * 0.32
      + vec3(0.53, 0.68, 1.0) * stars;
  }

  float cloudNoise(vec2 p) {
    vec2 cell = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(cell), hash(cell + vec2(1, 0)), f.x),
      mix(hash(cell + vec2(0, 1)), hash(cell + 1.0), f.x), f.y);
  }
`;

export const blackHoleFragment = /* glsl */ `
  ${sceneLighting}
  ${deepSky}
  varying vec2 vUv;
  uniform float uDiskSpin;

  vec3 diskEmission(float r, float longitude, float approaching) {
    float inner = smoothstep(6.0, 6.85, r);
    float outer = 1.0 - smoothstep(14.0, 28.0, r);
    float heat = pow(6.0 / r, 2.35);
    // Gravitational redshift + subtle relativistic Doppler beaming on the approaching side.
    float redshift = sqrt(1.0 - 2.0 / r);
    float beaming = 1.0 + approaching * (0.28 * pow(6.0 / r, 0.65));
    float heatShift = clamp(heat * redshift * beaming, 0.0, 1.35);
    float phase = longitude - uDiskSpin * pow(6.0 / r, 1.5);
    float shock = uKickStrength * exp(-uKickAge * 3.9)
      * exp(-abs(r - (6.3 + uKickAge * 43.0)) * 0.74);
    phase += sin(r * 0.87 + longitude * 3.0) * (uMids * 0.25 + shock * 0.95);
    vec2 flow = vec2(cos(phase), sin(phase));
    // Sample turbulence in a continuous 2D plane to avoid an angular seam.
    float shear = cloudNoise(flow * (r * 0.92) + vec2(r * 0.55, 0.0));
    float grain = cloudNoise(flow * (r * 2.24) + vec2(r * 1.3, 11.0));
    float filaments = sin(r * 5.5 + shear * 5.0 + sin(3.0 * phase - r * 0.72));
    float detail = 0.39 + shear * 0.45 + grain * (0.12 + uBrightness * 0.14) + filaments * 0.10;
    // Look 3 winds the gas into two trailing spiral arms.
    float arms = 0.5 + 0.5 * cos(2.0 * phase + log(r) * 7.0);
    detail *= mix(1.0, 0.28 + 1.35 * pow(arms, 2.2), uVariants.z);
    float band = spectrum(clamp((r - 6.0) / 18.0, 0.0, 1.0));
    // Looks: amber accretion disk, blue-white quasar, violet spiral.
    vec3 ember = vec3(0.73, 0.052, 0.014) * uVariants.x
      + vec3(0.06, 0.16, 0.78) * uVariants.y + vec3(0.42, 0.03, 0.46) * uVariants.z;
    vec3 gold = vec3(1.0, 0.39, 0.083) * uVariants.x
      + vec3(0.30, 0.62, 1.0) * uVariants.y + vec3(0.95, 0.22, 0.62) * uVariants.z;
    vec3 hot = vec3(1.0, 0.87, 0.58) * uVariants.x
      + vec3(0.86, 0.95, 1.0) * uVariants.y + vec3(0.62, 0.95, 1.0) * uVariants.z;
    vec3 hue = mix(ember, gold, smoothstep(0.07, 0.48, heatShift));
    hue = mix(hue, hot, smoothstep(0.31, 0.72, heatShift));
    hue = mix(hue, vec3(1.0, 0.93, 0.65), clamp(shock * 0.82, 0.0, 1.0));
    float illumination = 1.48 + uBass * 0.85 + uLoudness * 0.42 + shock * 2.2 + band * 0.86;
    return hue * inner * outer * heatShift * detail * illumination;
  }

  vec4 traceDisk(vec2 radial, float b) {
    // The orbit plane contains the line of sight and the pixel's impact vector.
    // Each look views the disk from its own angle; crossfades swing the camera
    // smoothly without audio jitter.
    float tilt = dot(vec3(0.24, 0.085, 0.90), uVariants)
      + sin(uTime * 0.22) * 0.035;
    float crossing = atan(-sin(tilt), cos(tilt) * radial.y);
    if (crossing < 0.0) crossing += 0.5 * TAU;

    float u = 0.0;
    float du = 1.0 / b;
    float angle = 0.0;
    float transmission = 1.0;
    vec3 light = vec3(0.0);

    // Backward Schwarzschild ray, u = 1/r and u'' = 3u² - u.
    const float STEP = 0.08;
    for (int i = 0; i < 84; ++i) {
      float halfVelocity = du + 0.5 * STEP * u * (3.0 * u - 1.0);
      float nextU = u + STEP * halfVelocity;
      float nextDu = halfVelocity + 0.5 * STEP * nextU * (3.0 * nextU - 1.0);
      if (angle + STEP >= crossing) {
        // Hermite interpolation smooths the apparent disk where it crosses
        // integration steps. Use the same ray for foreground and lensed arcs.
        float t = (crossing - angle) / STEP;
        float hitU = mix(u, nextU, t * t * (3.0 - 2.0 * t))
          + STEP * t * (1.0 - t) * mix(du, -nextDu, t);
        if (hitU > 1.0 / 28.0 && hitU < 1.0 / 6.0) {
          float r = 1.0 / hitU;
          float longitude = atan(cos(crossing) / cos(tilt), radial.x * sin(crossing));
          light += transmission * diskEmission(r, longitude, -radial.x);
          transmission *= 1.0 - 0.94 * smoothstep(6.0, 7.8, r)
            * (1.0 - smoothstep(13.0, 28.0, r));
        }
        crossing += 0.5 * TAU;
      }
      if (nextU <= 0.0 || nextU >= 0.5 || transmission < 0.08) break;
      du = nextDu;
      angle += STEP;
      u = nextU;
    }
    return vec4(light, transmission);
  }

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / min(uResolution.x, uResolution.y);
    // Slow, weightless celestial roll — never jerked by audio transients.
    vec2 diskPlane = rotate(p, 0.11 + sin(uTime * 0.18) * 0.045);
    float radius = length(diskPlane);
    float b = radius * 43.0;
    float edge = 0.5 * fwidth(b);
    const float CRITICAL_IMPACT = sqrt(27.0);
    float shadow = smoothstep(CRITICAL_IMPACT - edge, CRITICAL_IMPACT + edge, b);
    vec4 disk = vec4(0.0, 0.0, 0.0, 1.0);
    if (b > 0.35 && b < 28.0) disk = traceDisk(diskPlane / radius, b);

    float halo = exp(-length(diskPlane * vec2(1.0, 3.0)) * 7.5);
    vec3 haloTint = vec3(0.26, 0.056, 0.017) * uVariants.x
      + vec3(0.05, 0.12, 0.34) * uVariants.y + vec3(0.22, 0.04, 0.26) * uVariants.z;
    vec3 scatteredLight = haloTint * halo * (0.055 + uBass * 0.055);
    // Crisp relativistic photon ring hugging the event horizon shadow.
    float ringDist = b - CRITICAL_IMPACT;
    float photonRing = exp(-abs(ringDist) * 3.6) * smoothstep(-0.25, 0.15, ringDist);
    vec3 ringTint = vec3(1.0, 0.72, 0.34) * uVariants.x
      + vec3(0.68, 0.88, 1.0) * uVariants.y + vec3(0.95, 0.58, 1.0) * uVariants.z;
    vec3 photonLight = ringTint * photonRing * (0.36 + uKick * 0.55 + uHiHat * 0.35 + uLoudness * 0.22);
    vec3 light = disk.rgb + photonLight + (starfield(p) + scatteredLight) * disk.a * shadow;
    if (uVariants.y > 0.0) {
      // Quasar look: twin polar jets, knotted and pushed outward by the bass.
      float along = abs(diskPlane.y);
      float spread = 0.006 + along * 0.075;
      float beam = exp(-abs(diskPlane.x) / spread) * smoothstep(0.1, 0.16, along)
        * exp(-along * (1.7 - uBassLevel * 0.7));
      float knots = 0.55 + 0.45 * sin(along * 46.0 - uTime * 7.0 - uBassLevel * 3.0);
      light += vec3(0.40, 0.62, 1.0) * beam * knots * uVariants.y
        * (0.35 + uBassLevel * 0.9 + uBeat * 0.3) * shadow;
    }
    gl_FragColor = vec4(film(musicStage(light, vUv)), 1.0);
    #include <colorspace_fragment>
  }
`;
