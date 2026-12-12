import { deepSky } from "./astronomyShaders";
import { sceneLighting } from "./cinematicShaders";
import {
  PULSAR_HATS,
  PULSAR_KICKS,
  PULSAR_NOISE_SIZE,
  PULSAR_SNARES,
} from "./pulsarMotion";

/**
 * The pulsar is drawn from analytic shapes in an orthographic 3D view: a disk
 * plane through the star's equator, dipole field lines solved per pixel, and
 * two cones along the magnetic axis. `PulsarMotion` supplies the axes and the
 * age of every event.
 */
export const pulsarFragment = /* glsl */ `
  ${sceneLighting}
  ${deepSky}
  varying vec2 vUv;
  uniform sampler2D uWaves;
  uniform sampler2D uNoise;
  uniform vec3 uKicks[${PULSAR_KICKS}];
  uniform vec3 uSnares[${PULSAR_SNARES}];
  uniform vec3 uHats[${PULSAR_HATS}];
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

  // Value noise from a tiling texture. Hashing it per call, as cloudNoise
  // does, costs this scene more than everything else it draws.
  float noise(vec2 p) {
    vec2 cell = floor(p);
    vec2 f = p - cell;
    f = f * f * (3.0 - 2.0 * f);
    return textureLod(uNoise, (cell + f + 0.5) / ${PULSAR_NOISE_SIZE.toFixed(1)}, 0.0).r;
  }

  float fbm(vec2 p) {
    float sum = noise(p) * 0.55;
    p = rotate(p * 2.07, 0.6);
    sum += noise(p) * 0.28;
    p = rotate(p * 2.13, 0.6);
    return sum + noise(p) * 0.17;
  }

  vec3 byLook(vec3 a, vec3 b, vec3 c) {
    return a * uVariants.x + b * uVariants.y + c * uVariants.z;
  }

  // Signed angle between two directions, -PI to PI.
  float turnTo(float a, float b) {
    return mod(a - b + 0.5 * TAU, TAU) - 0.5 * TAU;
  }

  // Bass: dipole field lines, r = L sin^2(angle from the magnetic axis),
  // plucked like strings. Each pair lies in a plane through that axis, so a
  // 2x2 inverse takes the pixel into the plane.
  vec3 fieldLines(vec2 p, vec3 m, float star, vec3 tint, vec3 hot) {
    vec3 a = normalize(cross(uSpinAxis, m));
    vec3 b = cross(m, a);
    float pixel = uZoom / min(uResolution.x, uResolution.y);
    vec3 light = vec3(0.0);
    for (int k = 0; k < 5; ++k) {
      float spread = (float(k) + 0.5) * TAU / 10.0 + 0.35 * uVariants.z * length(p) * 6.0;
      vec3 e = a * cos(spread) + b * sin(spread);
      float det = m.x * e.y - m.y * e.x;
      float open = smoothstep(0.04, 0.22, abs(det));
      if (open <= 0.0) continue;
      float alpha = (p.x * e.y - p.y * e.x) / det;
      float beta = (m.x * p.y - m.y * p.x) / det;
      float r2 = alpha * alpha + beta * beta + 1e-6;
      float r = sqrt(r2);
      float depth = alpha * m.z + beta * e.z;
      // Hidden where the line passes behind the star.
      float seen = depth < 0.0 ? smoothstep(star, star * 1.08, length(p)) : 1.0;
      seen *= smoothstep(star * 0.92, star * 1.1, r) * (0.5 + 0.5 * smoothstep(-0.35, 0.3, depth));
      float polar = atan(abs(beta), alpha);
      for (int shell = 0; shell < 2; ++shell) {
        float s = float(shell);
        float reach = (0.25 + s * 0.17) * (1.0 + uSwell * 0.42 - uTension * 0.38);
        float lobe = sin(polar * uBassLobes + s * 1.7) * sin(uBassPhase + float(k) * 1.9 + s * 2.4);
        if (r > reach * 1.2 + 0.05) continue;
        float l = reach * (1.0 + lobe * uSwell * 0.15);
        float f = r - l * beta * beta / r2;
        float r4 = r2 * r2;
        float fa = alpha / r + 2.0 * l * beta * beta * alpha / r4;
        float fb = beta / r - 2.0 * l * beta / r2 + 2.0 * l * beta * beta * beta / r4;
        vec2 slope = vec2(fa * e.y - fb * m.y, fb * m.x - fa * e.x) / det;
        float d = abs(f) / max(length(slope), 0.001);
        float width = 0.0008 + uSwell * 0.0016;
        float core = 1.0 - smoothstep(width, width + pixel * 1.6, d);
        float glow = exp(-d * (95.0 - uSwell * 45.0));
        // Each kick sends a charge from the poles out to the equator.
        float charge = uKickStrength * exp(-uKickAge * 4.5)
          * exp(-pow((abs(polar - 0.25 * TAU) - (1.45 - uKickAge * 5.0)) * 5.0, 2.0));
        float level = (0.10 + uSwell * 0.85) * (1.0 - s * 0.42);
        light += mix(tint, hot, clamp(uSwell * 0.35 + charge, 0.0, 1.0))
          * (core * 0.95 + glow * 0.30) * (level + charge * 1.5) * seen * open;
      }
    }
    return light;
  }

  // Downbeat: a cone of light along the magnetic axis, widening into a glare
  // as it swings past the viewer. Its length carries the live spectrum.
  vec3 beam(vec2 p, vec3 axis, float star, vec3 tint, float power) {
    float flat2 = max(length(axis.xy), 0.06);
    vec2 dir = axis.xy / max(length(axis.xy), 1e-4);
    float along = dot(p, dir);
    float across = dot(p, vec2(-dir.y, dir.x));
    float reach = along / flat2;
    float width = 0.005 + max(reach, 0.0) * (0.052 + uFlare * 0.05);
    float core = 0.0;
    float level = 0.0;
    if (reach > 0.0 && abs(across) < width * 2.6) {
      float body = exp(-pow(across / width, 2.0));
      core = exp(-pow(across / (width * 0.28), 2.0));
      float start = smoothstep(star * 0.55, star * 1.3, reach);
      if (axis.z < 0.0) start *= smoothstep(star * 0.96, star * 1.05, length(p));
      float streams = noise(vec2(reach * 7.0 - uTime * 5.0, across / width * 1.6 + 7.0));
      float tone = spectrum(clamp(0.04 + reach * 0.85, 0.0, 0.96));
      float pulse = exp(-pow((reach - uFlareAge * 2.1) * 8.0, 2.0)) * exp(-uFlareAge * 1.6);
      level = (body * (0.18 + streams * 0.40 + tone * 0.45) + core * 0.55)
        * start * exp(-reach * 1.15) * (0.55 + 0.45 * axis.z) * (0.50 + uFlare * 2.0 + pulse * 1.6);
    }
    float facing = pow(max(axis.z, 0.0), 9.0);
    float r = length(p);
    float glare = facing * (0.16 + uFlare * 1.25)
      * (exp(-r * 8.0) * 0.8 + exp(-abs(p.y) * 150.0 - abs(p.x) * 2.6) * 0.55
        + exp(-pow((r - 0.31) * 46.0, 2.0)) * 0.05);
    return mix(tint, vec3(1.0), clamp(core * 0.4 + glare * 0.3, 0.0, 0.75)) * (level + glare) * power;
  }

  // Snare and claps: forked lightning from the crust and a ring of shards.
  vec3 starquake(vec2 p, float star, vec3 tint) {
    float r = length(p);
    float angle = atan(p.y, p.x + 1e-5);
    float light = 0.0;
    for (int i = 0; i < ${PULSAR_SNARES}; ++i) {
      float age = uSnares[i].x;
      if (age > 1.1) continue;
      float strength = uSnares[i].y;
      float seed = uSnares[i].z;
      if (age < 0.34) {
        float grown = star + 0.12 + age * 3.4;
        float fade = exp(-age * 10.0) * (0.6 + 0.4 * hash(vec2(floor(age * 45.0), seed)));
        // Nothing to draw past the longest bolt.
        for (int bolt = 0; bolt < 5 && r < grown * 1.2; ++bolt) {
          float id = float(bolt) + seed;
          float base = hash(vec2(id, 3.7)) * TAU;
          // The jags never stray further than half a radian.
          if (abs(turnTo(angle, base)) > 0.65) continue;
          float jag = (noise(vec2(r * 17.0, id * 5.1)) - 0.5) * 0.75
            + (noise(vec2(r * 55.0, id * 9.3)) - 0.5) * 0.22;
          float d = abs(turnTo(angle, base + jag)) * r;
          float tip = (0.6 + 0.6 * hash(vec2(id, 8.1))) * grown;
          float length2 = smoothstep(star * 0.9, star * 1.1, r) * (1.0 - smoothstep(tip * 0.7, tip, r));
          light += (exp(-d * 520.0) * 2.4 + exp(-d * 60.0) * 0.30) * length2 * fade * strength;
        }
      }
      float cells = 46.0;
      float turned = angle / TAU * cells + seed;
      float cell = floor(turned);
      float pick = hash(vec2(mod(cell, cells), floor(seed * 10.0)));
      float front = star + 0.03 + (0.62 + pick * 0.55) * (1.0 - exp(-age * 2.3));
      float dash = exp(-pow((fract(turned) - 0.5) * cells * r * 0.17 * 6.0, 2.0))
        * smoothstep(0.045, 0.0, abs(r - front));
      light += step(0.45, pick) * dash * exp(-age * 4.2) * strength * 1.15;
    }
    return tint * light;
  }

  // Hats: glints scattered over the belt, a new set on each hit.
  float glints(vec2 belt, float radius) {
    float lanes = 15.0;
    float lane = floor(radius * lanes);
    float cells = floor(7.0 + lane * 5.0);
    float turned = (atan(belt.y, belt.x + 1e-5) / TAU + 0.5) * cells;
    float cell = floor(turned);
    vec2 local = vec2((fract(turned) - 0.5) * TAU * radius / cells, (fract(radius * lanes) - 0.5) / lanes);
    vec2 id = vec2(cell, lane);
    local -= (vec2(hash(id + 4.0), hash(id + 9.0)) - 0.5) * 0.026;
    float shape = exp(-length(local) * 210.0)
      + exp(-abs(local.x) * 900.0 - abs(local.y) * 85.0) * 0.8
      + exp(-abs(local.y) * 900.0 - abs(local.x) * 85.0) * 0.8;
    float lit = 0.0;
    for (int i = 0; i < ${PULSAR_HATS}; ++i) {
      float chosen = step(0.80, hash(id + floor(uHats[i].z * 37.0)));
      lit += chosen * uHats[i].y * exp(-uHats[i].x * 8.5);
    }
    return shape * lit * smoothstep(0.16, 0.24, radius) * (1.0 - smoothstep(0.78, 1.0, radius));
  }

  void main() {
    float side = min(uResolution.x, uResolution.y);
    vec2 p = ((vUv - 0.5) * uResolution / side + uShake) / uZoom;
    float r = length(p);
    vec2 outward = p / max(r, 1e-4);
    float angle = atan(p.y, p.x + 1e-5);
    vec3 m = uMagneticAxis;

    vec3 kickTint = mix(byLook(vec3(1.0, 0.46, 0.12), vec3(1.0, 0.17, 0.36), vec3(0.78, 1.0, 0.22)), uPrimary, 0.16);
    vec3 bassTint = mix(byLook(vec3(0.06, 0.26, 1.0), vec3(0.40, 0.08, 1.0), vec3(0.0, 0.52, 0.62)), uSecondary, 0.22);
    vec3 snareTint = byLook(vec3(0.88, 0.80, 1.0), vec3(1.0, 0.78, 0.52), vec3(1.0, 0.34, 0.86));
    vec3 hatTint = byLook(vec3(0.62, 0.95, 1.0), vec3(0.80, 0.86, 1.0), vec3(0.92, 1.0, 0.66));
    vec3 beamTint = mix(byLook(vec3(0.36, 0.70, 1.0), vec3(0.66, 0.45, 1.0), vec3(0.34, 1.0, 0.80)), uAccent, 0.18);

    // The equatorial plane, seen at an angle.
    vec3 facing = uFacing;
    vec3 sideways = cross(uSpinAxis, facing);
    float depth = -dot(uSpinAxis.xy, p) / max(uSpinAxis.z, 0.2);
    vec3 onDisk = vec3(p, depth);
    vec2 belt = vec2(dot(onDisk, facing), dot(onDisk, sideways));
    float radius = length(belt);
    float beltAngle = atan(belt.y, belt.x + 1e-5);

    float kickGlow = uKickStrength * exp(-uKickAge * 9.0);
    float star = 0.066 * (1.0 + kickGlow * 0.22 + uSwell * 0.05 - uTension * 0.30);
    float behindStar = depth < 0.0 ? smoothstep(star * 0.97, star * 1.04, r) : 1.0;

    // Kick: rings on the disk, each carrying its own waveform. They bend the
    // stars behind them too.
    vec3 rings = vec3(0.0);
    float lens = 0.0;
    float fold = abs(beltAngle) / (0.5 * TAU);
    for (int i = 0; i < ${PULSAR_KICKS}; ++i) {
      float age = uKicks[i].x;
      if (age > 2.0) continue;
      float strength = uKicks[i].y;
      float wave = texture2D(uWaves, vec2(0.004 + fold * 0.992, (uKicks[i].z + 0.5) / ${PULSAR_KICKS.toFixed(1)})).r * 2.0 - 1.0;
      float front = 0.05 + age * (0.50 + strength * 0.20);
      float d = radius - front - wave * 0.026 * strength * smoothstep(0.0, 0.25, age);
      float fade = strength * exp(-age * 1.9) * (1.0 - smoothstep(1.5, 2.0, age));
      float width = 0.0022 + 0.005 * exp(-age * 3.0);
      float crest = 1.0 - smoothstep(width, width + 3.0 / side, abs(d));
      float wake = d < 0.0 ? exp(d * 20.0) : exp(-d * 190.0);
      vec3 heat = mix(kickTint, vec3(1.0, 0.90, 0.74), exp(-age * 5.0) * 0.7);
      rings += heat * (crest * 1.7 + wake * 0.42) * fade;
      lens += exp(-pow(d * 16.0, 2.0)) * fade;
    }

    // Drop: a shell of light with split colors, outrunning everything.
    float burst = uDrop.y;
    float dropAge = uDrop.x;
    float shell = 1.9 * (1.0 - exp(-dropAge * 1.7));
    float shellFade = burst * exp(-dropAge * 1.5);
    lens += exp(-pow((r - shell) * 7.0, 2.0)) * shellFade * 3.0;

    vec2 bent = p - outward * lens * 0.045;
    float nebula = fbm(bent * 2.6 + vec2(uTime * 0.018, 3.0));
    float dustLane = fbm(bent * 5.4 - vec2(2.0, uTime * 0.026) + nebula * 1.6);
    float calm = 1.0 - uDrive;
    vec3 light = starfield(bent) * (1.0 + calm * 0.5);
    light += mix(bassTint, beamTint, dustLane) * pow(nebula, 2.6) * smoothstep(0.25, 0.8, dustLane)
      * (0.10 + calm * 0.22 + uMids * 0.10) * exp(-r * 1.1);

    // Wind: matter the beams fling off, trailing behind them in two arms.
    float arms = 0.5 + 0.5 * cos(2.0 * (beltAngle - uTurns * TAU + radius * 10.0));
    float wind = pow(arms, 5.0) * fbm(vec2(beltAngle * 2.0 + radius * 5.0, radius * 13.0 - uTime * 1.4) + 5.0);
    light += mix(beamTint, bassTint, smoothstep(0.1, 0.7, radius)) * wind * exp(-radius * 3.1)
      * smoothstep(star, star + 0.09, radius) * (0.14 + uMids * 0.75) * behindStar;

    // Build: matter streaks inward, faster and denser toward the drop.
    if (uTension > 0.01) {
      float lanes = 110.0;
      float lane = floor((angle / TAU + 0.5) * lanes);
      float pick = hash(vec2(lane, 17.0));
      float run = fract(r * 1.2 + uInfall * (0.8 + pick * 0.9) + pick * 9.0);
      float centre = fract((angle / TAU + 0.5) * lanes) - 0.5;
      float streak = exp(-pow(centre * r * 22.0, 2.0)) * smoothstep(0.0, 0.05, run) * exp(-run * 9.0);
      light += mix(kickTint, vec3(1.0), 0.45) * streak * step(1.0 - uTension * 0.8, pick)
        * uTension * 0.95 * smoothstep(star, star + 0.12, r);
      light += kickTint * exp(-pow((radius - 0.17) * 20.0, 2.0)) * uTension * uTension * 0.30 * behindStar;
    }

    light += rings * behindStar;
    light += hatTint * glints(belt, radius) * behindStar * 1.25;
    light += fieldLines(p, m, star, bassTint * 1.3, mix(bassTint, vec3(0.75, 0.92, 1.0), 0.7));

    // Singing, or the melody in a breakdown: a curtain of light around it all.
    float voice = max(uVocal * 0.85, uMids * calm * 0.55);
    float drape = r - 0.40 - 0.035 * sin(angle * 3.0 + uTime * 0.5) - 0.05 * (noise(vec2(angle * 2.0 + uTime * 0.2, 2.0)) - 0.5);
    float curtain = drape > 0.0 ? exp(-drape * 8.5) : exp(drape * 60.0);
    float folds = 0.35 + 0.65 * noise(outward * 11.0 + vec2(uTime * 0.35, -uTime * 0.2));
    light += mix(beamTint, snareTint, 0.5 + 0.5 * sin(angle * 2.0 + uTime * 0.3)) * curtain * folds * voice * 0.34;

    // The far beam passes behind the star, the near one in front.
    vec3 back = m.z > 0.0 ? -m : m;
    light += beam(p, back, star, beamTint, 1.0);

    // Corona: the spectrum standing on the limb.
    float limb = r - star;
    float tone = spectrum(0.10 + 0.72 * abs(turnTo(angle, uTurns * TAU)) / (0.5 * TAU));
    float flame = 0.006 + tone * tone * 0.085;
    light += mix(beamTint, kickTint, clamp(tone * 0.7 + kickGlow, 0.0, 1.0))
      * exp(-max(limb, 0.0) / flame) * (0.26 + tone * 0.65 + kickGlow * 0.8);

    // The star: hot magnetic poles, a rotating crust, cracks on each clap.
    float disk = 1.0 - smoothstep(star - 1.5 / side, star + 1.5 / side, r);
    if (disk > 0.0) {
      vec3 n = vec3(p / star, sqrt(max(0.0, 1.0 - r * r / (star * star))));
      vec3 a = normalize(cross(uSpinAxis, m));
      vec3 crust = vec3(dot(n, a), dot(n, cross(m, a)), dot(n, m));
      float plates = fbm(crust.xy * 3.1 + crust.z * 2.3);
      float poles = exp(-(1.0 - abs(crust.z)) * 11.0);
      float quake = 0.0;
      for (int i = 0; i < ${PULSAR_SNARES}; ++i) quake += uSnares[i].y * exp(-uSnares[i].x * 7.0);
      float fault = abs(noise(crust.xy * 4.6 + crust.z * 3.0 + uSnares[0].z) - 0.5);
      vec3 surface = mix(beamTint, bassTint, plates) * (0.04 + plates * plates * 0.55) * (0.35 + 0.65 * n.z)
        + beamTint * pow(1.0 - n.z, 2.0) * 1.1
        + mix(beamTint, vec3(1.0), 0.6) * poles * (1.15 + uFlare * 1.4)
        + mix(kickTint, vec3(1.0), 0.55) * (kickGlow * 1.5 + uTension * 0.7)
        + snareTint * exp(-fault * 42.0) * quake * 2.2;
      light = mix(light, surface, disk);
    }

    light += starquake(p, star, snareTint);
    light += beam(p, -back, star, beamTint, 1.0);

    // After a drop a second pair of beams crosses the first for a few bars.
    float over = burst * exp(-dropAge / 5.5) * smoothstep(0.05, 0.4, dropAge) * uDrive;
    if (over > 0.02) {
      vec3 cross2 = normalize(cross(uSpinAxis, m));
      light += beam(p, cross2, star, kickTint, over * 0.95) + beam(p, -cross2, star, kickTint, over * 0.95);
    }
    if (burst > 0.0 && dropAge < 20.0) {
      vec3 split = exp(-pow((vec3(r) - shell * vec3(1.0, 0.965, 0.93)) * vec3(17.0), vec3(2.0)));
      light += split * mix(vec3(1.0), kickTint, 0.35) * shellFade * 1.7;
      // Torn gas stays behind and drifts out for several bars.
      float spreadOut = 0.16 + 0.62 * (1.0 - exp(-dropAge * 0.7)) + dropAge * 0.02;
      vec2 gas = p / spreadOut;
      vec2 warp = gas * 2.2 + uDrop.z + vec2(fbm(gas * 2.9 + uDrop.z), fbm(gas * 2.9 - uDrop.z)) * 1.9;
      float ridge = 1.0 - abs(fbm(warp * 1.5) * 2.0 - 1.0);
      float torn = (pow(ridge, 16.0) * 1.25 + pow(ridge, 5.0) * 0.16)
        * smoothstep(0.35, 0.9, length(gas)) * (1.0 - smoothstep(0.95, 1.45, length(gas)));
      light += mix(kickTint, snareTint, noise(gas * 3.0 + 4.0)) * torn * burst * exp(-dropAge / 4.5) * 0.95;
      light += mix(vec3(1.0), kickTint, 0.65) * burst * exp(-dropAge * 5.5) * exp(-r * r * 5.0) * 1.5;
    }

    // A build closes the view in around the star.
    light *= 1.0 - uTension * 0.75 * smoothstep(0.30, 0.95, r * uZoom);
    // Overlapping glows wash toward grey; pull the hues back apart.
    light = musicStage(light, vUv);
    float grey = dot(light, vec3(0.30, 0.55, 0.15));
    light = max(mix(vec3(grey), light, 1.5), 0.0);
    light *= smoothstep(-0.05, 0.16, grey);
    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;
