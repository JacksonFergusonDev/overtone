import { sceneLighting } from "./cinematicShaders";

const deepSky = /* glsl */ `
  vec3 starfield(vec2 p) {
    float glow = exp(-dot(p * vec2(1.1, 1.65), p * vec2(1.1, 1.65)) * 4.0);
    float stars = dust(p, 150.0) * 0.24 + dust(p + vec2(0.33, 1.73), 72.0) * 0.33;
    return BLACK * 0.55 + vec3(0.014, 0.022, 0.044) * glow * 0.40
      + vec3(0.53, 0.68, 1.0) * stars;
  }
`;

export const blackHoleFragment = /* glsl */ `
  ${sceneLighting}
  ${deepSky}
  varying vec2 vUv;

  vec3 diskEmission(float r, float longitude, float velocityTowardCamera) {
    float inner = smoothstep(6.0, 7.4, r);
    float outer = 1.0 - smoothstep(18.0, 28.0, r);
    float heat = pow(6.0 / r, 2.15);
    // Orbital speed, gravitational redshift, and relativistic beaming in M = 1 units.
    float speed = inversesqrt(r - 2.0);
    float shift = sqrt(1.0 - 3.0 / r) / (1.0 - speed * velocityTowardCamera);
    float brightness = shift * shift * shift * shift;

    float phase = longitude - uTime * 0.57 * pow(6.0 / r, 1.5);
    float ripples = sin(2.0 * phase - r * 0.53 + sin(3.0 * phase + r * 0.34) * 0.64);
    float streams = sin(r * 4.15 + 0.9 * ripples + 1.6 * sin(5.0 * phase - r * 0.85));
    float knots = 0.5 + 0.5 * sin(7.0 * phase + r + 1.1 * streams);
    float band = spectrum(clamp((r - 6.0) / 18.0, 0.0, 1.0));
    vec3 ember = vec3(1.0, 0.105, 0.014);
    vec3 gold = vec3(1.0, 0.48, 0.125);
    vec3 hot = vec3(1.0, 0.91, 0.70);
    vec3 hue = mix(ember, gold, clamp(heat * 1.2 + shift * 0.24, 0.0, 1.0));
    hue = mix(hue, hot, smoothstep(0.35, 0.95, heat * shift) * 0.75);
    return hue * inner * outer * heat * brightness
      * (0.31 + 0.19 * ripples + 0.11 * streams + 0.15 * knots)
      * (1.5 + 0.36 * uBass + 0.26 * uDownbeat + band * 0.8);
  }

  vec3 traceDisk(vec2 p, float b) {
    vec2 radial = p / b;
    // The orbit plane contains the line of sight and the pixel's impact vector.
    // Solve for its intersections with the inclined disk plane.
    float tilt = 0.27 + sin(uTime * 0.13) * 0.045;
    float crossing = atan(-sin(tilt), cos(tilt) * radial.y);
    if (crossing < 0.0) crossing += 0.5 * TAU;

    float u = 0.0;
    float du = 1.0 / b;
    float angle = 0.0;
    float transmission = 1.0;
    vec3 light = vec3(0.0);

    // Backward Schwarzschild null geodesic. With u = 1/r the orbit obeys
    // u'' = 3u² - u. Velocity Verlet keeps the fixed angular step inexpensive.
    const float STEP = 0.10;
    for (int i = 0; i < 66; ++i) {
      float halfVelocity = du + 0.5 * STEP * u * (3.0 * u - 1.0);
      float nextU = u + STEP * halfVelocity;
      if (angle + STEP >= crossing) {
        float hitU = mix(u, nextU, (crossing - angle) / STEP);
        if (hitU > 1.0 / 28.0 && hitU < 1.0 / 6.0) {
          float r = 1.0 / hitU;
          float sinHit = sin(crossing);
          float longitude = atan(cos(crossing) / cos(tilt), radial.x * sinHit);
          // The forward photon travels opposite the traced ray. Its
          // tangential direction cosine is b sqrt(1 - 2/r) / r.
          float velocity = -cos(tilt) * radial.x * b * sqrt(1.0 - 2.0 / r) / r;
          light += transmission * diskEmission(r, longitude, velocity);
          transmission *= 1.0 - 0.88 * smoothstep(6.0, 8.0, r)
            * (1.0 - smoothstep(16.0, 28.0, r));
        }
        crossing += 0.5 * TAU;
      }
      if (nextU <= 0.0 || nextU >= 0.5 || transmission < 0.14) break;
      du = halfVelocity + 0.5 * STEP * nextU * (3.0 * nextU - 1.0);
      angle += STEP;
      u = nextU;
    }
    return light;
  }

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / min(uResolution.x, uResolution.y);
    vec2 diskPlane = rotate(p, 0.14);
    float b = length(diskPlane) * 43.0;
    float shadow = smoothstep(5.13, 5.26, b);
    vec3 light = starfield(p) * shadow;
    if (b > 0.35 && b < 29.1) light += traceDisk(diskPlane * 43.0, b);
    float halo = exp(-length(diskPlane * vec2(1.0, 3.5)) * 6.1);
    light += vec3(0.28, 0.075, 0.019) * halo * (0.10 + uBass * 0.05) * shadow;

    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;

export const pulsarFragment = /* glsl */ `
  ${sceneLighting}
  ${deepSky}
  varying vec2 vUv;

  float nebulaNoise(vec2 p) {
    vec2 cell = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(cell), hash(cell + vec2(1, 0)), f.x),
      mix(hash(cell + vec2(0, 1)), hash(cell + 1.0), f.x), f.y);
  }

  vec3 windNebula(vec2 p) {
    vec2 equator = p * vec2(1.0, 2.5);
    float r = length(equator);
    float angle = atan(equator.y, equator.x + 0.00001);
    float cloud = nebulaNoise(equator * 11.0) * 0.66
      + nebulaNoise(rotate(equator, 0.53) * 32.0) * 0.24
      + nebulaNoise(equator * 77.0) * 0.10;
    float envelope = exp(-pow(r * 3.5, 1.8));
    float shock = exp(-abs(r - 0.087 - uBass * 0.004) * 150.0);
    float trail = smoothstep(0.087, 0.15, r) * exp(-r * 5.5);
    float pattern = sin(r * 165.0 - uTime * 3.2 + 3.8 * cloud
      + sin(angle * 3.0 + r * 26.0) * 0.85);
    float arcs = 0.25 + 0.75 * smoothstep(0.27, 0.74,
      cloud + 0.13 * sin(angle * 2.0 + r * 11.0));
    float wisps = pow(max(0.0, pattern), 3.0) * trail * mix(1.0, arcs, smoothstep(0.11, 0.27, r));
    float front = 0.42 + 0.58 * smoothstep(-0.92, 0.87, sin(angle));
    float band = spectrum(clamp(r * 2.4, 0.0, 1.0));
    vec3 violet = vec3(0.30, 0.097, 0.82);
    vec3 cyan = mix(vec3(0.16, 0.71, 1.0), uAccent, 0.22);
    vec3 warm = vec3(0.89, 0.22, 0.13);
    vec3 cloudTint = mix(violet, warm, smoothstep(0.39, 0.75, cloud));
    return cloudTint * pow(cloud, 2.0) * envelope * 0.29
      + cyan * shock * front * (0.32 + 0.18 * uBass + 0.23 * uDownbeat)
      + mix(violet, cyan, front) * wisps * (0.32 + 0.60 * band + 0.18 * uMids);
  }

  vec3 magneticBeam(vec2 p, vec3 axis) {
    float projected = max(length(axis.xy), 0.01);
    vec2 direction = axis.xy / projected;
    float axial = dot(p, direction);
    float along = axial / projected;
    float lateral = abs(dot(p, vec2(-direction.y, direction.x)));
    float spread = 0.005 + max(along, 0.0) * 0.13;
    float cone = exp(-pow(lateral / spread, 1.8));
    float spindle = exp(-pow(lateral / (spread * 0.22), 1.75));
    float falloff = exp(-max(along, 0.0) * 6.6) * smoothstep(0.0, 0.020, along);
    float pulses = 0.46 + 0.54 * pow(0.5 + 0.5 * sin(along * 55.0 - uTime * 7.5), 5.0);
    float brightness = 0.53 + 0.47 * smoothstep(-0.65, 0.72, axis.z);
    vec3 blue = mix(vec3(0.19, 0.29, 0.95), uPrimary, 0.30);
    return brightness * projected * falloff * (blue * cone * (0.23 + uHighs * 0.28)
      + mix(vec3(0.42, 0.72, 1.0), uAccent, 0.35) * spindle * pulses
        * (0.45 + uBeat * 0.27));
  }

  void main() {
    vec2 p = (vUv - 0.5) * uResolution / min(uResolution.x, uResolution.y);
    vec2 aligned = rotate(p, -0.37);
    // The oblique magnetic poles sweep around the fixed spin axis.
    vec3 spin = normalize(vec3(0.0, 0.91, 0.42));
    vec3 transverse = vec3(1.0, 0.0, 0.0);
    float phase = uTime * 1.85;
    vec3 magnetic = spin * 0.77
      + 0.638 * (transverse * cos(phase) + cross(spin, transverse) * sin(phase));

    float r = length(p);
    vec3 light = starfield(p) + windNebula(aligned);
    light += magneticBeam(aligned, magnetic) + magneticBeam(aligned, -magnetic);
    float jetAxis = abs(aligned.y);
    float jet = exp(-abs(aligned.x + sin(aligned.y * 28.0) * 0.011) * 54.0)
      * exp(-jetAxis * 7.0) * smoothstep(0.01, 0.08, jetAxis);
    light += vec3(0.32, 0.13, 0.63) * jet * 0.15;
    light += vec3(0.34, 0.60, 1.0) * exp(-r * 48.0) * (0.44 + uBass * 0.15);
    light += vec3(0.71, 0.84, 1.0) * exp(-r * r * 21000.0) * (2.1 + uBeat * 0.8);

    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;
