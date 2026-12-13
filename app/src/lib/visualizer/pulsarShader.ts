import { PULSAR_HATS, PULSAR_KICKS, PULSAR_SNARES } from "./pulsarMotion";

/**
 * Pulsar's shaders. The star sits at the origin of view space (x right, y up,
 * z toward the viewer, 1 = the short side of the window) and the camera looks
 * at it from `CAMERA` away. Nothing is simulated: every particle's position
 * follows from its random seed and the uniforms, so seeks and resizes are
 * free.
 *
 * Passes, in order: fog at low resolution, then the star and the particles in
 * linear HDR, then bloom, then a filmic grade to the screen.
 */
const common = /* glsl */ `
  precision highp float;
  precision highp sampler3D;
  uniform vec2 uResolution;
  uniform float uTime;
  uniform vec3 uVariants;
  uniform float uMids;
  uniform float uVocal;
  uniform float uKickAge;
  uniform float uKickStrength;
  uniform sampler2D uSpectrum;
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform sampler3D uNoise;
  uniform sampler2D uWaves;
  uniform vec4 uRings[${PULSAR_KICKS}];
  uniform vec3 uShards[${PULSAR_SNARES}];
  uniform vec2 uGlints[${PULSAR_HATS}];
  uniform float uQuake;
  uniform vec3 uDrop;
  uniform vec3 uSpinAxis;
  uniform vec3 uMagneticAxis;
  uniform vec3 uFacing;
  uniform float uTurns;
  uniform float uZoom;
  uniform vec2 uShake;
  uniform float uDrive;
  uniform float uTension;
  uniform float uFlare;
  uniform float uFlareAge;
  uniform float uSwell;
  uniform float uBassPhase;
  uniform float uBassLobes;
  uniform float uInfall;
  uniform float uDiskTurns;

  const float TAU = 6.2831853;
  const float CAMERA = 1.55;

  vec3 byLook(vec3 a, vec3 b, vec3 c) {
    return a * uVariants.x + b * uVariants.y + c * uVariants.z;
  }

  // Each look is one cool tone, one hot tone, and near-white for highlights.
  vec3 coolTone() {
    return mix(byLook(vec3(0.16, 0.38, 1.0), vec3(0.50, 0.30, 0.95), vec3(0.42, 0.62, 0.72)), uSecondary, 0.10);
  }
  vec3 hotTone() {
    return mix(byLook(vec3(1.0, 0.34, 0.09), vec3(1.0, 0.24, 0.22), vec3(1.0, 0.12, 0.05)), uPrimary, 0.06);
  }
  vec3 paleTone() {
    return byLook(vec3(0.72, 0.86, 1.0), vec3(1.0, 0.84, 0.80), vec3(0.92, 0.97, 1.0));
  }

  float starRadius() {
    return 0.074 * (1.0 + uKickStrength * exp(-uKickAge * 9.0) * 0.16 + uSwell * 0.05 - uTension * 0.26);
  }
  float kickGlow() {
    return uKickStrength * exp(-uKickAge * 9.0);
  }
  float dropShell() {
    return 1.9 * (1.0 - exp(-uDrop.x * 1.7));
  }
  float dropShellFade() {
    return uDrop.y * exp(-uDrop.x * 1.5);
  }
  // How bright the second pair of beams is after a drop.
  float crossed() {
    return uDrop.y * exp(-uDrop.x / 5.5) * smoothstep(0.05, 0.4, uDrop.x) * uDrive;
  }
  float spectrum(float band) {
    return textureLod(uSpectrum, vec2(band, 0.5), 0.0).r;
  }
  float noise3(vec3 p) {
    return textureLod(uNoise, p, 0.0).r;
  }
`;

const pointPrelude = /* glsl */ `
  ${common}
  attribute vec4 seed;
  uniform float uDefocus;
  varying vec3 vLight;
  varying float vBokeh;

  float hash1(float n) {
    return fract(sin(n) * 43758.5453);
  }
  vec3 onSphere(float a, float b) {
    float z = a * 2.0 - 1.0;
    return vec3(sqrt(max(0.0, 1.0 - z * z)) * vec2(cos(b * TAU), sin(b * TAU)), z);
  }
  // A bell curve from two uniform numbers.
  float bell(float a, float b) {
    return sqrt(-2.0 * log(max(a, 1e-4))) * cos(b * TAU);
  }

  // Projects the particle, spreading its light over a wider disc the further
  // it is from the plane of focus.
  void emit(vec3 p, vec3 light, float size) {
    float w = (CAMERA - p.z) / CAMERA;
    float side = min(uResolution.x, uResolution.y);
    if (w < 0.08) {
      gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
      gl_PointSize = 1.0;
      return;
    }
    // Hidden where the star stands between the particle and the camera.
    float star = starRadius();
    vec3 ray = normalize(p - vec3(0.0, 0.0, CAMERA));
    float nearest = length(cross(vec3(0.0, 0.0, CAMERA), ray));
    if (p.z < 0.0) light *= smoothstep(star * 0.985, star * 1.015, nearest);

    float unit = side / 1080.0;
    float sharp = size * unit / w;
    float blur = abs(1.0 / w - 1.0) * uDefocus * side;
    float wide = min(sqrt(sharp * sharp + blur * blur), 44.0 * unit);
    float drawn = max(wide, 1.35);
    vLight = light * (sharp * sharp) / (drawn * drawn);
    vBokeh = smoothstep(4.0, 12.0, drawn);
    gl_PointSize = drawn;
    vec2 at = (p.xy * uZoom / w + uShake) * 2.0 * side / uResolution;
    gl_Position = vec4(at, 0.0, 1.0);
    if (max(max(vLight.r, vLight.g), vLight.b) < 0.0004) gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
  }
`;

export const pulsarPointFragment = /* glsl */ `
  precision highp float;
  varying vec3 vLight;
  varying float vBokeh;

  void main() {
    float r = length(gl_PointCoord - 0.5) * 2.0;
    float soft = exp(-r * r * 3.2) * 1.9 * smoothstep(1.0, 0.8, r);
    float disc = smoothstep(1.0, 0.86, r) * (0.75 + 0.25 * r * r);
    gl_FragColor = vec4(vLight * mix(soft, disc, vBokeh), 1.0);
  }
`;

/**
 * Bass: particles streaming along the star's magnetic field. Each rides a
 * dipole line, r = L sin^2(angle from the magnetic axis), and every line
 * vibrates like a string at the pitch of the bass.
 */
export const pulsarFieldVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    vec3 m = uMagneticAxis;
    vec3 a = normalize(cross(uSpinAxis, m));
    vec3 b = cross(m, a);
    float star = starRadius();

    float meridians = 14.0;
    float meridian = floor(seed.x * meridians);
    float shell = floor(seed.z * seed.z * 5.0);
    float strand = meridian + shell * 31.0;
    float stray = bell(fract(seed.x * meridians), seed.w);
    // Most particles hug a line; the rest fill the space between as haze.
    float loose = fract(seed.w * 57.0) < 0.22 ? 0.16 : 0.010;

    float l = (0.20 + shell * 0.105 + hash1(strand) * 0.06) * (1.0 + uSwell * 0.40 - uTension * 0.36);
    l *= 1.0 + stray * loose * 0.6;
    float run = fract(seed.y + uTime * (0.020 + 0.018 * hash1(strand + 3.0)));
    float foot = asin(sqrt(min(0.98, star / l)));
    float polar = mix(foot, 0.5 * TAU - foot, run);
    float s = sin(polar);
    float r = l * s * s;

    float longitude = (meridian + 0.5 * mod(shell, 2.0)) / meridians * TAU
      + stray * loose + 2.1 * uVariants.z * r;
    // The pluck: a standing wave between the two feet of the line.
    float pluck = sin(polar * uBassLobes + strand) * sin(uBassPhase + strand * 1.9) * uSwell * s;
    longitude += pluck * 0.17;
    r *= 1.0 + pluck * 0.10;
    vec3 p = r * (s * (cos(longitude) * a + sin(longitude) * b) + cos(polar) * m);

    // Each kick sends a charge from the poles out to the equator.
    float travel = (abs(polar - 0.25 * TAU) - (1.45 - uKickAge * 5.0)) * 5.0;
    float charge = uKickStrength * exp(-uKickAge * 4.5 - travel * travel);
    float level = (0.035 + uSwell * 0.34) * (1.0 - shell * 0.13) * smoothstep(star * 0.9, star * 2.6, r) + charge * 0.9;
    vec3 tint = mix(coolTone(), paleTone(), clamp(uSwell * 0.30 + charge * 0.7 + pluck * pluck * 2.0, 0.0, 0.9));
    emit(p, tint * level * (0.35 + 1.3 * fract(seed.w * 91.0)) * (loose > 0.1 ? 0.45 : 1.0), 1.85);
  }
`;

/**
 * Kicks, hats, and the build: a sheet of matter around the star's equator.
 * Each kick crosses it as a real wave whose height is that kick's waveform,
 * hats light up single grains, and a build drags the whole sheet inward.
 */
export const pulsarDiskVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    vec3 side = cross(uSpinAxis, uFacing);
    float u = fract(seed.x - uInfall * (0.030 + 0.030 * seed.w));
    float radius = 0.125 * exp(u * 2.45);
    float edge = smoothstep(0.0, 0.05, u) * smoothstep(1.0, 0.75, u);

    float grain = fract(seed.y * 173.0);
    float angle = (seed.y + uDiskTurns * (0.75 + 0.5 * seed.z)) * TAU - log(radius) * 2.2;
    vec2 belt = vec2(cos(angle), sin(angle));

    // Gas is clumpy: density follows noise that turns with the sheet.
    vec2 drift = belt * radius;
    float c = cos(uDiskTurns * TAU), sn = sin(uDiskTurns * TAU);
    drift = mat2(c, -sn, sn, c) * drift;
    float clump = noise3(vec3(drift * 1.5, 0.3 + uTime * 0.008)) * 0.62 + noise3(vec3(drift * 4.1, 0.7)) * 0.38;
    clump = smoothstep(0.36, 0.72, clump);
    float arms = 0.5 + 0.5 * cos(2.0 * (angle - uTurns * TAU + log(radius) * 3.4));
    arms *= arms;

    float lift = bell(fract(seed.z * 331.0), fract(seed.w * 127.0)) * 0.010 * (0.4 + radius * 1.6);
    float crest = 0.0;
    float young = 0.0;
    float turned = mod(angle + 0.5 * TAU, TAU) - 0.5 * TAU;
    float fold = abs(turned) / (0.5 * TAU);
    for (int i = 0; i < ${PULSAR_KICKS}; ++i) {
      vec4 ring = uRings[i];
      float d = radius - ring.x;
      if (ring.y < 0.004 || abs(d) > 0.22) continue;
      // Steep in front, with a wake behind.
      float front = exp(-d * d * (d > 0.0 ? 1800.0 : 420.0));
      float wave = textureLod(uWaves, vec2(0.004 + fold * 0.992, (float(i) + 0.5) / ${PULSAR_KICKS.toFixed(1)}), 0.0).r * 2.0 - 1.0;
      lift += (front * 0.030 + wave * front * 0.070) * ring.y * smoothstep(0.1, 0.3, radius);
      crest += front * ring.y;
      young = max(young, front * ring.w);
    }
    float blast = exp(-pow((radius - dropShell()) * 7.0, 2.0)) * dropShellFade();
    lift += blast * 0.28 * bell(seed.w, seed.z);

    vec3 p = radius * (belt.x * uFacing + belt.y * side) + lift * uSpinAxis;

    float tone = spectrum(clamp(0.05 + u * 0.8, 0.0, 0.95));
    float level = (0.05 + clump * 0.50 * (0.4 + arms) + tone * tone * 0.45) * (0.35 + uDrive * 0.5 + uMids * 0.35);
    level *= exp(-u * 1.1) * 1.5;
    level += crest * 2.2 + blast * 0.8;
    level += uTension * exp(-u * 4.0) * 0.6;
    float heat = clamp(crest * 1.3 + blast + uTension * exp(-u * 3.0) * 0.8 + exp(-u * 9.0) * 0.35, 0.0, 1.0);
    vec3 tint = mix(mix(coolTone(), paleTone(), 0.25 * clump), hotTone(), heat);
    tint = mix(tint, paleTone(), clamp(young * young * 0.45 + blast * 0.3, 0.0, 0.6));
    vec3 light = tint * level * edge * (0.3 + 1.4 * grain * grain);

    float spark = 0.0;
    for (int i = 0; i < ${PULSAR_HATS}; ++i) {
      if (uGlints[i].y > 0.0) spark += step(0.990, hash1(seed.y * 917.0 + uGlints[i].x)) * uGlints[i].y;
    }
    // Uneven grains, brightest near the star, so they never read as a starfield.
    light += paleTone() * spark * edge * exp(-u * 1.7) * (3.0 + 34.0 * grain * grain * grain);
    emit(p, light, 1.7 + spark * 0.8);
  }
`;

/**
 * Downbeats: matter thrown out along the magnetic poles. The flare runs up
 * the beam as it swings past the viewer, and a drop adds a second pair.
 */
export const pulsarBeamVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    vec3 m = uMagneticAxis;
    vec3 a = normalize(cross(uSpinAxis, m));
    float over = crossed();
    bool second = fract(seed.w * 4.0) < 0.4;
    float power = second ? over * 0.8 : 1.0;
    vec3 axis = second ? a : m;
    vec3 right = second ? m : a;
    vec3 up = cross(axis, right);
    if (seed.w < 0.5) axis = -axis;

    float run = fract(seed.x + uTime * (0.16 + 0.20 * seed.y));
    float reach = run * run * 1.9;
    float spread = sqrt(fract(seed.y * 71.0));
    spread *= spread;
    float width = 0.008 + reach * (0.070 + uFlare * 0.045);
    float swirl = seed.z * TAU + log(reach + 0.05) * 5.0 - uTime * 1.6;
    float fray = (noise3(vec3(reach * 1.4 - uTime * 0.35, seed.z * 0.6, 0.2)) - 0.5) * 0.10 * reach;
    vec3 p = axis * (starRadius() * 0.8 + reach)
      + (right * cos(swirl) + up * sin(swirl)) * (width * spread + fray);

    float tone = spectrum(clamp(0.04 + reach * 0.75, 0.0, 0.96));
    float pulse = exp(-pow((reach - uFlareAge * 2.1) * 6.0, 2.0) - uFlareAge * 1.6);
    float level = (0.10 + tone * 0.55) * (0.45 + uFlare * 2.1) + pulse * 2.4;
    level *= exp(-reach * 1.5) * smoothstep(0.0, 0.04, run) * (1.0 - smoothstep(0.85, 1.0, run)) * power;
    vec3 tint = mix(coolTone(), paleTone(), clamp(0.35 + (1.0 - spread) * 0.4 + pulse * 0.3, 0.0, 1.0));
    if (second) tint = mix(tint, hotTone(), 0.75);
    emit(p, tint * level * (0.4 + fract(seed.z * 53.0)), 1.6);
  }
`;

/**
 * Snares and claps: the crust splits and throws plasma out of a few vents.
 * Each vent's spray is drawn out into filaments by the spread of speeds.
 */
export const pulsarQuakeVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    int slot = int(min(floor(seed.w * ${PULSAR_SNARES.toFixed(1)}), ${(PULSAR_SNARES - 1).toFixed(1)}));
    vec3 shard = uShards[slot];
    if (shard.z < 0.002) {
      gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
      gl_PointSize = 1.0;
      return;
    }
    float jet = floor(seed.x * 420.0);
    float vent = floor(jet / 70.0);
    vec3 vented = onSphere(hash1(vent * 3.1 + shard.x), hash1(vent * 7.7 + shard.x * 1.3));
    vec3 thrown = onSphere(hash1(jet * 5.3 + shard.x), hash1(jet * 2.9 + shard.x));
    vec3 dir = normalize(vented + thrown * (0.20 + 0.45 * hash1(jet * 4.1)) + onSphere(seed.y, fract(seed.x * 420.0)) * 0.030);
    float pace = hash1(jet * 1.7 + shard.x);
    float speed = 0.16 + 1.0 * pace * pace;
    float lag = pow(seed.z, 1.6);
    float flown = shard.y * speed * (1.0 - lag * 0.75);
    // Plasma is dragged round with the field as it climbs.
    vec3 p = dir * (starRadius() + flown * 1.25);
    p += cross(uMagneticAxis, p) * flown * 2.2;
    p += (vec3(noise3(p * 1.7), noise3(p * 1.7 + 0.37), noise3(p * 1.7 + 0.71)) - 0.5) * flown * 0.9;

    float level = shard.z * (1.0 - lag * 0.8) * mix(3.0, 12.0, smoothstep(0.0, 0.25, flown));
    vec3 tint = mix(paleTone(), hotTone(), clamp(shard.y * 0.9 + lag * 0.3, 0.1, 0.85));
    emit(p, tint * level * (0.4 + 1.2 * seed.y * seed.y), 1.4);
  }
`;

/**
 * The drop: the star blows off a shell. A thin front outruns everything, and
 * the torn gas behind it hangs in the air for several bars.
 */
export const pulsarDropVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    float age = uDrop.x;
    vec3 dir = onSphere(seed.x, seed.y);
    vec3 id = vec3(uDrop.z * 0.137);
    // Pull particles toward the creases of a noise field to make filaments.
    bool front = seed.z < 0.22;
    vec3 q = dir * 0.52 + id;
    for (int i = 0; i < (front ? 0 : 2); ++i) {
      vec3 slope = vec3(noise3(q + vec3(0.02, 0.0, 0.0)), noise3(q + vec3(0.0, 0.02, 0.0)), noise3(q + vec3(0.0, 0.0, 0.02))) - noise3(q);
      float crease = noise3(q) - 0.5;
      dir = normalize(dir - slope * sign(crease) * min(abs(crease) * 14.0, 1.6));
      q = dir * 0.52 + id;
    }
    float depth = noise3(dir * 0.9 + id * 1.7);
    float gas = (0.16 + 0.72 * (1.0 - exp(-age * 0.8)) + age * 0.018)
      * (0.45 + depth * 0.95 + (fract(seed.z * 37.0) - 0.5) * (0.05 + 0.35 * seed.w * seed.w));
    float r = front ? dropShell() * (1.0 - 0.10 * seed.w * seed.w * seed.w) : gas;
    vec3 p = dir * r;
    float turn = age * 0.12;
    p = p * cos(turn) + cross(uSpinAxis, p) * sin(turn) + uSpinAxis * dot(uSpinAxis, p) * (1.0 - cos(turn));
    p += (vec3(noise3(p * 0.9 + uTime * 0.01), noise3(p * 0.9 + 0.4), noise3(p * 0.9 + 0.8 - uTime * 0.01)) - 0.5) * 0.16 * min(age, 2.0);

    float level = front
      ? dropShellFade() * 2.6 * pow(1.0 - abs(dir.z), 2.5)
      : uDrop.y * (exp(-age / 3.8) * 0.42 + exp(-age * 3.0) * 0.40);
    level *= smoothstep(0.0, 0.04, age);
    vec3 tint = mix(hotTone(), coolTone(), smoothstep(0.35, 0.75, depth + (seed.w - 0.5) * 0.2));
    tint = mix(tint, paleTone(), front ? 0.6 : exp(-age * 4.0) * 0.25);
    emit(p, tint * level * (0.3 + 1.4 * fract(seed.w * 211.0)), 1.6);
  }
`;

/** Fine dust out to the edges of the view, for depth. Singing lights it up. */
export const pulsarDustVertex = /* glsl */ `
  ${pointPrelude}

  void main() {
    vec3 p = vec3((seed.x - 0.5) * 3.4, (seed.y - 0.5) * 2.4, mix(-1.5, 1.15, seed.z));
    vec3 warp = vec3(noise3(p * 0.45 + uTime * 0.006), noise3(p * 0.45 + 0.33), noise3(p * 0.45 + 0.66 - uTime * 0.005)) - 0.5;
    p += warp * 0.75;
    float voice = max(uVocal * 0.85, uMids * (1.0 - uDrive) * 0.6);
    float r = length(p);
    float curtain = exp(-pow((r - 0.62 - warp.x * 0.5) * 4.5, 2.0));
    float level = 0.07 + voice * (0.15 + curtain * 2.2);
    level *= 0.25 + 0.9 * pow(seed.w, 14.0);
    vec3 tint = mix(coolTone(), paleTone(), 0.35 + 0.45 * seed.w * voice);
    emit(p, tint * level, 1.9);
  }
`;

const rays = /* glsl */ `
  varying vec2 vUv;

  vec3 viewRay() {
    float side = min(uResolution.x, uResolution.y);
    vec2 at = ((vUv - 0.5) * uResolution / side - uShake) / uZoom;
    return normalize(vec3(at, -CAMERA));
  }
`;

/** Thin gas in the star's light, marched along each ray at low resolution. */
export const pulsarFogFragment = /* glsl */ `
  ${common}
  ${rays}
  const int STEPS = 22;

  // Light inside the cones along an axis, with the downbeat running up them.
  float cones(vec3 p, vec3 axis) {
    float along = dot(p, axis);
    float reach = abs(along);
    float across = length(p - axis * along);
    float width = 0.016 + reach * (0.085 + uFlare * 0.06);
    float body = exp(-across * across / (width * width));
    float pulse = exp(-pow((reach - uFlareAge * 2.1) * 4.5, 2.0) - uFlareAge * 1.6);
    return body * exp(-reach * 1.7) * (0.35 + uFlare * 1.9 + pulse * 2.2) / (0.25 + reach);
  }

  void main() {
    vec3 ray = viewRay();
    vec3 eye = vec3(0.0, 0.0, CAMERA);
    vec3 cool = coolTone();
    vec3 hot = hotTone();
    vec3 pale = paleTone();
    float star = starRadius();
    float voice = max(uVocal * 0.85, uMids * (1.0 - uDrive) * 0.6);
    float glow = 0.30 + kickGlow() * 1.1 + uSwell * 0.35 + uTension * 0.15;
    float over = crossed();
    vec3 second = normalize(cross(uSpinAxis, uMagneticAxis));
    float shell = dropShell();
    float shellFade = dropShellFade();
    float ember = uDrop.y * exp(-uDrop.x / 3.0);

    // Stop at the star's surface where the ray hits it.
    float b = dot(eye, ray);
    float hit = b * b - dot(eye, eye) + star * star;
    float far = hit > 0.0 ? -b - sqrt(hit) : 2.6;
    float start = 0.55;
    float stride = (2.6 - start) / float(STEPS);
    vec3 light = vec3(0.0);
    for (int i = 0; i < STEPS; ++i) {
      float t = start + (float(i) + 0.5) * stride;
      if (t > far) break;
      vec3 p = eye + ray * t;
      float r = length(p);
      vec3 q = p * 0.42 + vec3(uTime * 0.006, -uTime * 0.004, 0.0);
      float gas = noise3(q) * 0.60 + noise3(q * 2.7 + 0.3) * 0.28 + noise3(q * 6.1) * 0.12;
      float density = smoothstep(0.42, 0.85, gas) * 1.5 + 0.03;
      float fall = 1.0 / (0.05 + r * r * 5.0);
      vec3 lit = mix(cool, hot, clamp(kickGlow() * 0.6 + uTension * 0.7 + ember * 0.8, 0.0, 0.9)) * fall * glow * 0.045;
      lit += mix(cool, pale, 0.45) * cones(p, uMagneticAxis) * 0.42;
      if (over > 0.02) lit += hot * cones(p, second) * over * 0.36;
      lit += cool * (0.004 + voice * 0.055) * smoothstep(1.4, 0.3, r);
      lit += mix(hot, pale, 0.2) * exp(-pow((r - shell) * 6.0, 2.0)) * shellFade * 0.045;
      light += lit * density * stride;
    }
    gl_FragColor = vec4(light, 1.0);
  }
`;

/** The star itself over the fog: a dark body, a thin rim, and glowing faults. */
export const pulsarStarFragment = /* glsl */ `
  ${common}
  ${rays}
  uniform sampler2D uFog;

  void main() {
    vec3 light = textureLod(uFog, vUv, 0.0).rgb;
    vec3 ray = viewRay();
    vec3 eye = vec3(0.0, 0.0, CAMERA);
    float star = starRadius();
    float b = dot(eye, ray);
    float miss = sqrt(max(dot(eye, eye) - b * b, 0.0));
    float pixel = CAMERA / (min(uResolution.x, uResolution.y) * uZoom);
    float cover = 1.0 - smoothstep(star - pixel, star + pixel, miss);
    vec3 cool = coolTone();
    vec3 hot = hotTone();
    vec3 pale = paleTone();
    float kick = kickGlow();

    if (cover > 0.0) {
      float hit = sqrt(max(star * star - miss * miss, 0.0));
      vec3 n = normalize(eye + ray * (-b - hit));
      vec3 m = uMagneticAxis;
      vec3 a = normalize(cross(uSpinAxis, m));
      vec3 crust = vec3(dot(n, a), dot(n, cross(m, a)), dot(n, m));
      float facing = max(dot(n, -ray), 0.0);
      float rim = pow(1.0 - facing, 4.5);

      float rough = noise3(crust * 0.21 + 0.2) * 0.6 + noise3(crust * 0.63) * 0.4;
      // Bend the lookup, or the cracks follow the noise's own grid.
      vec3 bent = crust.yzx * 0.15 + crust * 0.06 + uShards[0].x * 0.01;
      bent += (vec3(noise3(crust * 0.31 + 0.1), noise3(crust * 0.31 + 0.4), noise3(crust * 0.31 + 0.7)) - 0.5) * 0.16;
      float fault = abs(noise3(bent) - 0.5);
      float seams = exp(-fault * 150.0) + exp(-fault * 22.0) * 0.07;
      float polar = 1.0 - abs(crust.z);
      float poles = exp(-polar * 90.0) + exp(-polar * 14.0) * 0.16;

      vec3 surface = cool * (0.004 + rough * rough * 0.018);
      surface += mix(cool, pale, 0.5) * rim * (0.9 + uSwell * 0.9 + kick * 1.6);
      surface += mix(hot, pale, 0.15 + uQuake * 0.5) * seams * (0.03 + uQuake * 5.0 + kick * 0.25 + uTension * 1.8);
      surface += pale * poles * (1.6 + uFlare * 4.0);
      surface += hot * (kick * 0.05 + uTension * uTension * 0.35) * rough;
      light = mix(light, surface, cover);
    }
    // A hairline of light hugging the limb, standing taller on loud bands.
    float limb = max(miss - star, 0.0);
    float angle = atan(ray.y, ray.x + 1e-5) / TAU;
    float band = 0.10 + 0.70 * abs(fract(angle - uTurns + 0.5) * 2.0 - 1.0);
    // Averaged over neighboring bands, whose steps would show as wedges.
    float tone = 0.0;
    for (int i = -4; i <= 4; ++i) {
      tone += spectrum(band + float(i) * 0.022) * (5.0 - abs(float(i))) / 25.0;
    }
    float reach = 0.0035 + tone * tone * 0.020;
    light += mix(mix(cool, pale, 0.5), hot, clamp(kick + uTension * 0.6, 0.0, 0.8))
      * exp(-limb / reach) * (1.0 - cover) * (0.35 + tone * 0.9 + kick * 1.8);
    gl_FragColor = vec4(light, 1.0);
  }
`;

/**
 * Bloom, first half: each level averages a 13-tap neighborhood of the one
 * above it. The first weighs taps down by their brightness so that a single
 * hot particle does not flicker.
 */
export const pulsarBloomDownFragment = /* glsl */ `
  precision highp float;
  varying vec2 vUv;
  uniform sampler2D uSource;
  uniform vec2 uTexel;
  uniform float uFirst;

  vec3 tap(float x, float y) {
    return textureLod(uSource, vUv + vec2(x, y) * uTexel, 0.0).rgb;
  }
  vec4 box(vec3 a, vec3 b, vec3 c, vec3 d, float share) {
    vec3 mean = (a + b + c + d) * 0.25;
    float weight = share * mix(1.0, 1.0 / (1.0 + max(max(mean.r, mean.g), mean.b)), uFirst);
    return vec4(mean * weight, weight);
  }

  void main() {
    vec3 a = tap(-2.0, 2.0), b = tap(0.0, 2.0), c = tap(2.0, 2.0);
    vec3 d = tap(-2.0, 0.0), e = tap(0.0, 0.0), f = tap(2.0, 0.0);
    vec3 g = tap(-2.0, -2.0), h = tap(0.0, -2.0), i = tap(2.0, -2.0);
    vec3 j = tap(-1.0, 1.0), k = tap(1.0, 1.0), l = tap(-1.0, -1.0), m = tap(1.0, -1.0);
    vec4 sum = box(j, k, l, m, 0.5) + box(a, b, d, e, 0.125) + box(b, c, e, f, 0.125)
      + box(d, e, g, h, 0.125) + box(e, f, h, i, 0.125);
    gl_FragColor = vec4(sum.rgb / sum.w, 1.0);
  }
`;

/** Bloom, second half: widens the level below and adds it to this one. */
export const pulsarBloomUpFragment = /* glsl */ `
  precision highp float;
  varying vec2 vUv;
  uniform sampler2D uSource;
  uniform sampler2D uWider;
  uniform vec2 uTexel;
  uniform vec2 uShares;

  vec3 tap(float x, float y) {
    return textureLod(uWider, vUv + vec2(x, y) * uTexel, 0.0).rgb;
  }

  void main() {
    vec3 wider = tap(0.0, 0.0) * 4.0
      + (tap(-1.0, 0.0) + tap(1.0, 0.0) + tap(0.0, -1.0) + tap(0.0, 1.0)) * 2.0
      + tap(-1.0, -1.0) + tap(1.0, -1.0) + tap(-1.0, 1.0) + tap(1.0, 1.0);
    vec3 here = textureLod(uSource, vUv, 0.0).rgb;
    gl_FragColor = vec4(here * uShares.x + wider / 16.0 * uShares.y, 1.0);
  }
`;

/** Grades the HDR picture for the screen. */
export const pulsarGradeFragment = /* glsl */ `
  ${common}
  varying vec2 vUv;
  uniform sampler2D uPicture;
  uniform sampler2D uBloom;

  // AgX by Troy Sobotka, in Benjamin Wrensch's polynomial fit (MIT). Bright
  // colors lose saturation the way film does instead of clipping to neon.
  vec3 agx(vec3 v) {
    const mat3 inset = mat3(
      0.842479062253094, 0.0423282422610123, 0.0423756549057051,
      0.0784335999999992, 0.878468636469772, 0.0784336,
      0.0792237451477643, 0.0791661274605434, 0.879142973793104);
    const mat3 outset = mat3(
      1.19687900512017, -0.0528968517574562, -0.0529716355144438,
      -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
      -0.0990297440797205, -0.0989611768448433, 1.15107367264116);
    v = inset * v;
    v = clamp((log2(max(v, vec3(1e-10))) + 12.47393) / 16.5, 0.0, 1.0);
    vec3 v2 = v * v;
    vec3 v4 = v2 * v2;
    v = 15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v + 0.4298 * v2 + 0.1191 * v - 0.00232;
    // A steeper, richer look than AgX's flat default.
    v = pow(max(v, 0.0), vec3(1.55));
    float grey = dot(v, vec3(0.2126, 0.7152, 0.0722));
    v = mix(vec3(grey), v, 1.62);
    return pow(max(outset * v, 0.0), vec3(2.2));
  }

  float grain(vec2 at) {
    return fract(52.9829189 * fract(dot(at, vec2(0.06711056, 0.00583715))));
  }

  void main() {
    float side = min(uResolution.x, uResolution.y);
    vec2 c = (vUv - 0.5) * uResolution / side;
    float r = length(c);
    vec2 outward = c / max(r, 1e-4) * side / uResolution;
    // The drop's front bends the picture as it crosses it.
    float front = (r - dropShell() * uZoom) * 9.0;
    float bend = exp(-front * front) * dropShellFade() * 0.030;
    vec2 at = vUv - outward * bend;
    // Lenses split color a little toward the edge, and more under the blast.
    vec2 split = outward * (r * r * 0.0016 + bend * 0.07);
    vec3 light = vec3(
      textureLod(uPicture, at - split, 0.0).r,
      textureLod(uPicture, at, 0.0).g,
      textureLod(uPicture, at + split, 0.0).b);
    light += textureLod(uBloom, at, 0.0).rgb;
    light += mix(hotTone(), paleTone(), 0.15) * uDrop.y * exp(-uDrop.x * 9.0) * exp(-r * r * 14.0) * 1.6;

    // A build closes the view in around the star.
    light *= 1.0 - uTension * 0.72 * smoothstep(0.28, 0.95, r);
    light *= 1.0 - 0.45 * smoothstep(0.35, 1.15, r);
    vec3 graded = agx(light * 1.4);
    float noise = grain(gl_FragCoord.xy + 5.588 * mod(floor(uTime * 24.0), 64.0)) - 0.5;
    graded += noise * (0.0025 + 0.02 * sqrt(graded) * (1.0 - graded));
    gl_FragColor = vec4(max(graded, 0.0), 1.0);
    #include <colorspace_fragment>
  }
`;
