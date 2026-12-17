import { filmGrade } from "./hdrShaders";
import { SPEAKER_DRIVERS, TRAVEL_TAPS } from "./speakerMotion";

/** Largest out-of-focus blur, as a share of the picture's height. */
export const SPEAKER_MAX_BLUR = 0.01;

/**
 * Speaker's shaders. A three-way tower speaker stands on a dark floor, lit by
 * one key light and one rim light, and each pixel traces its ray to it: the
 * cabinet is a rounded box, and the drivers are surfaces of revolution cut
 * into its front, found by marching the ray through the thin layer they fill.
 *
 * World units are meters. The speaker stands at the origin with its front at
 * z = FRONT, facing +z. Positions on the front (`b`) are x across and height
 * above the cabinet's base.
 *
 * Passes, in order: the speaker and the dust in linear HDR, with each pixel's
 * blur from depth of field in alpha, then bloom, then the blur at half size,
 * then a filmic grade to the screen.
 */
const common = /* glsl */ `
  precision highp float;
  precision highp sampler3D;
  uniform vec2 uResolution;
  uniform float uTime;
  uniform sampler3D uNoise;
  uniform vec3 uCamPos;
  uniform vec3 uCamRight;
  uniform vec3 uCamUp;
  uniform vec3 uCamForward;
  // 1 / tan(half the field of view), focus distance, and aperture.
  uniform vec3 uLens;
  uniform vec3 uKeyPos;
  uniform vec3 uKeyColor;
  uniform vec3 uRimPos;
  uniform vec3 uRimColor;
  uniform float uAir;

  const float TAU = 6.2831853;
  const float PI = 3.14159265;
  const float FRONT = 0.21;
  const float BASE = 0.025;
  const vec2 SUB = vec2(0.0, 0.33);
  const float SUB_R = 0.162;
  const vec2 WOOF = vec2(0.0, 0.665);
  const float WOOF_R = 0.105;
  const vec2 TWEET = vec2(0.0, 0.885);
  const float TWEET_R = 0.07;
  const vec2 PORT = vec2(0.0, 0.085);
  const float MAX_BLUR = ${SPEAKER_MAX_BLUR};

  float noise3(vec3 p) {
    return textureLod(uNoise, p, 0.0).r;
  }

  // Signed blur for something t meters from the camera, as a share of the
  // picture's height: negative in front of the focus, positive behind it.
  float blurAt(float t) {
    return clamp(uLens.z * (t - uLens.y) / max(t, 1e-3), -MAX_BLUR, MAX_BLUR);
  }
`;

/** The speaker, the floor, and the air, in linear HDR. */
export const speakerFragment = /* glsl */ `
  ${common}
  uniform vec2 uTravel[${SPEAKER_DRIVERS}];
  uniform float uDwell[${SPEAKER_DRIVERS * TRAVEL_TAPS}];
  varying vec2 vUv;

  const int TAPS = ${TRAVEL_TAPS};
  const float RELIEF_TOP = 0.007;
  const float RELIEF_BOTTOM = -0.075;
  const int RELIEF_STEPS = 18;

  // ---- The drivers ----

  // A rounded ring between two radii, as a share of the driver's radius.
  float ring(float x, float inner, float outer, float height) {
    float t = (x - (inner + outer) * 0.5) / ((outer - inner) * 0.5);
    return height * sqrt(max(0.0, 1.0 - t * t));
  }

  // Domed bolt heads around a trim ring, at radius 'at' (a share of R).
  float bolts(vec2 d, float r, float R, float count, float at) {
    float k = TAU / count;
    float a = mod(atan(d.y, d.x) + 0.3 + k * 0.5, k) - k * 0.5;
    vec2 p = vec2(r * cos(a) - at * R, r * sin(a));
    float q = length(p) / (0.026 * R);
    return 0.03 * R * sqrt(max(0.0, 1.0 - q * q));
  }

  // A cone driver at radius x (a share of its radius R), its moving parts
  // pushed out by e meters. Heights are meters above the front of the box.
  float coneDriver(float x, float R, float e) {
    // The trim ring, which doesn't move.
    if (x >= 0.86) return ring(x, 0.86, 1.0, 0.03 * R);
    float rim = -0.045 * R;
    // The rubber surround, which rolls between the cone and the frame.
    if (x >= 0.70) {
      float t = (x - 0.70) / 0.16;
      float s = 2.0 * t - 1.0;
      return mix(rim + e, -0.012 * R, t) + 0.05 * R * sqrt(max(0.0, 1.0 - s * s));
    }
    float neck = -0.30 * R;
    // The cone, steep at the neck and flaring toward the rim.
    if (x >= 0.26) {
      float t = (x - 0.26) / 0.44;
      return mix(neck, rim, 1.0 - pow(1.0 - t, 1.6)) + e;
    }
    // The dust cap.
    float t = x / 0.26;
    return neck + 0.12 * R * sqrt(max(0.0, 1.0 - t * t)) + e;
  }

  // A soft-dome tweeter in a shallow waveguide.
  float tweeter(float x, float R, float e) {
    if (x >= 0.90) return ring(x, 0.90, 1.0, 0.035 * R);
    float floorH = -0.16 * R;
    if (x >= 0.30) return floorH * pow(1.0 - (x - 0.30) / 0.60, 1.8);
    if (x >= 0.21) {
      float t = (x - 0.21) / 0.09;
      float s = 2.0 * t - 1.0;
      return mix(floorH + e, floorH, t) + 0.035 * R * sqrt(max(0.0, 1.0 - s * s));
    }
    float t = x / 0.21;
    return floorH + 0.13 * R * sqrt(max(0.0, 1.0 - t * t)) + e;
  }

  float portDistance(vec2 b) {
    vec2 q = b - PORT;
    q.x = max(abs(q.x) - 0.08, 0.0);
    return length(q) - 0.02;
  }

  // Height of the speaker's front at b, with the three cones out by e.
  float relief(vec2 b, vec3 e) {
    vec2 d = b - SUB;
    float r = length(d);
    if (r < SUB_R) {
      float x = r / SUB_R;
      float h = coneDriver(x, SUB_R, e.x);
      if (x >= 0.86) h += bolts(d, r, SUB_R, 8.0, 0.93);
      return h;
    }
    d = b - WOOF;
    r = length(d);
    if (r < WOOF_R) {
      float x = r / WOOF_R;
      float h = coneDriver(x, WOOF_R, e.y);
      if (x >= 0.86) h += bolts(d, r, WOOF_R, 6.0, 0.93);
      return h;
    }
    d = b - TWEET;
    r = length(d);
    if (r < TWEET_R) {
      float x = r / TWEET_R;
      float h = tweeter(x, TWEET_R, e.z);
      if (x >= 0.90) h += bolts(d, r, TWEET_R, 4.0, 0.95);
      return h;
    }
    float port = portDistance(b);
    if (port < 0.0) return -0.075 * smoothstep(0.0, 0.010, -port);
    return 0.0;
  }

  // Which part is at b: 0 front, 1 trim, 2 bolt, 3 surround, 4 cone,
  // 5 dust cap, 6 dome, 7 waveguide, 8 port. Also where in the driver it is.
  int partAt(vec2 b, out vec2 local, out float x) {
    local = b - SUB;
    float r = length(local);
    x = r / SUB_R;
    if (x < 1.0) {
      if (x >= 0.86) return bolts(local, r, SUB_R, 8.0, 0.93) > 1e-5 ? 2 : 1;
      return x >= 0.70 ? 3 : (x >= 0.26 ? 4 : 5);
    }
    local = b - WOOF;
    r = length(local);
    x = r / WOOF_R;
    if (x < 1.0) {
      if (x >= 0.86) return bolts(local, r, WOOF_R, 6.0, 0.93) > 1e-5 ? 2 : 1;
      return x >= 0.70 ? 3 : (x >= 0.26 ? 4 : 5);
    }
    local = b - TWEET;
    r = length(local);
    x = r / TWEET_R;
    if (x < 1.0) {
      if (x >= 0.90) return bolts(local, r, TWEET_R, 4.0, 0.95) > 1e-5 ? 2 : 1;
      return x >= 0.30 ? 7 : (x >= 0.21 ? 3 : 6);
    }
    local = b;
    x = 2.0;
    return portDistance(b) < 0.0 ? 8 : 0;
  }

  // Whether b is far enough from every driver and the port that the front
  // there is flat, unshadowed, and can't be hidden behind a raised ring.
  bool plainFront(vec2 b, float margin) {
    return length(b - SUB) > SUB_R + margin
      && length(b - WOOF) > WOOF_R + margin
      && length(b - TWEET) > TWEET_R + margin
      && portDistance(b) > margin;
  }

  int driverAt(vec2 b) {
    if (length(b - SUB) < SUB_R) return 0;
    if (length(b - WOOF) < WOOF_R) return 1;
    if (length(b - TWEET) < TWEET_R) return 2;
    return -1;
  }

  // Marches a ray that meets the front down through the layer the drivers
  // fill, and returns the distance to where it meets their surface.
  float marchRelief(vec3 o, vec3 d, vec3 e) {
    float t0 = (FRONT + RELIEF_TOP - o.z) / d.z;
    float t1 = (FRONT + RELIEF_BOTTOM - o.z) / d.z;
    // Steps of about 4 mm across the front: few when looking straight at it,
    // more when looking along it.
    float across = length(d.xy / d.z) * (RELIEF_TOP - RELIEF_BOTTOM);
    int steps = int(clamp(ceil(across / 0.004), 6.0, float(RELIEF_STEPS)));
    float stride = (t1 - t0) / float(steps);
    float before = t0;
    float t = t1;
    for (int i = 1; i <= RELIEF_STEPS; i++) {
      if (i > steps) break;
      float at = t0 + stride * float(i);
      vec3 p = o + d * at;
      if (p.z - FRONT < relief(vec2(p.x, p.y - BASE), e)) {
        t = at;
        break;
      }
      before = at;
    }
    for (int i = 0; i < 5; i++) {
      float mid = (before + t) * 0.5;
      vec3 p = o + d * mid;
      if (p.z - FRONT < relief(vec2(p.x, p.y - BASE), e)) t = mid;
      else before = mid;
    }
    return t;
  }

  // How much of the key light reaches p on the front, past the rings and
  // surrounds between them.
  float reliefShadow(vec3 p, vec3 l, vec3 e) {
    float shade = 1.0;
    float s = 0.002;
    for (int i = 0; i < 7; i++) {
      vec3 q = p + l * s;
      if (q.z > FRONT + RELIEF_TOP) break;
      float gap = q.z - FRONT - relief(vec2(q.x, q.y - BASE), e);
      shade = min(shade, clamp(10.0 * gap / s, 0.0, 1.0));
      if (shade < 0.01) break;
      s += 0.004 + s * 0.45;
    }
    return shade;
  }

  // ---- The cabinet and its plinth ----

  float roundBox(vec3 p, vec3 b, float r) {
    vec3 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0) - r;
  }

  float body(vec3 p) {
    float cabinet = roundBox(p - vec3(0.0, 0.555, 0.0), vec3(0.18, 0.53, 0.21), 0.012);
    float plinth = roundBox(p - vec3(0.0, 0.0125, 0.0), vec3(0.205, 0.0125, 0.235), 0.004);
    return min(cabinet, plinth);
  }

  vec3 bodyNormal(vec3 p) {
    const vec2 k = vec2(1.0, -1.0) * 0.0004;
    return normalize(
      k.xyy * body(p + k.xyy) + k.yyx * body(p + k.yyx)
      + k.yxy * body(p + k.yxy) + k.xxx * body(p + k.xxx));
  }

  bool traceBody(vec3 o, vec3 d, out float t) {
    vec3 inv = 1.0 / d;
    vec3 a = (vec3(-0.21, 0.0, -0.24) - o) * inv;
    vec3 b = (vec3(0.21, 1.09, 0.24) - o) * inv;
    vec3 near = min(a, b);
    vec3 far = max(a, b);
    float enter = max(max(near.x, near.y), near.z);
    float exit = min(min(far.x, far.y), far.z);
    t = max(enter, 0.0);
    if (exit < t) return false;
    for (int i = 0; i < 40; i++) {
      float h = body(o + d * t);
      if (h < 0.0001 + t * 0.00025) return true;
      t += h;
      if (t > exit) return false;
    }
    return true;
  }

  // How much of a light at distance 'reach' along l reaches p past the cabinet.
  float bodyShadow(vec3 p, vec3 l, float reach) {
    float shade = 1.0;
    float t = 0.01;
    for (int i = 0; i < 16; i++) {
      float h = body(p + l * t);
      shade = min(shade, 9.0 * h / t);
      if (shade < 0.005 || t > reach) break;
      t += clamp(h, 0.012, 0.25);
    }
    return clamp(shade, 0.0, 1.0);
  }

  // ---- Light ----

  struct Surface {
    vec3 albedo;
    float rough;
    float metal;
    float sheen;
  };

  // Light from a point source of the given color, falling off with distance.
  vec3 lightFrom(vec3 p, vec3 n, vec3 v, vec3 source, vec3 color, Surface s) {
    vec3 l = source - p;
    float d2 = max(dot(l, l), 1e-3);
    l *= inversesqrt(d2);
    float nl = dot(n, l);
    if (nl <= 0.0) return vec3(0.0);
    vec3 h = normalize(l + v);
    float nh = max(dot(n, h), 0.0);
    float nv = max(dot(n, v), 1e-3);
    float vh = max(dot(v, h), 0.0);
    float a = s.rough * s.rough;
    float a2 = a * a;
    float dd = nh * nh * (a2 - 1.0) + 1.0;
    float D = a2 / (PI * dd * dd);
    float k = (s.rough + 1.0) * (s.rough + 1.0) / 8.0;
    float G = nl / (nl * (1.0 - k) + k) * nv / (nv * (1.0 - k) + k);
    vec3 f0 = mix(vec3(0.04), vec3(0.55), s.metal);
    vec3 F = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
    vec3 spec = D * G * F / (4.0 * nv);
    vec3 diffuse = s.albedo * (1.0 - s.metal) / PI * nl;
    // Rubber and fabric catch light at grazing angles.
    vec3 sheen = vec3(0.05) * s.sheen * pow(1.0 - nv, 3.0) * nl;
    return (diffuse + spec + sheen) * color / d2;
  }

  vec3 lit(vec3 p, vec3 n, vec3 v, Surface s, float keyShade, float ao) {
    vec3 light = lightFrom(p, n, v, uKeyPos, uKeyColor, s) * keyShade;
    light += lightFrom(p, n, v, uRimPos, uRimColor, s);
    // A faint bounce from the room, in the key light's color.
    light += s.albedo * uKeyColor * 0.0015 * (0.6 + 0.4 * n.y) * ao;
    return light;
  }

  Surface frontSurface(int part, vec2 local, float x) {
    Surface s = Surface(vec3(0.014), 0.40, 0.0, 0.0);
    float mottle = noise3(vec3(local * 23.0, 0.37));
    if (part == 1) {
      s = Surface(vec3(0.03), 0.30, 1.0, 0.0);
    } else if (part == 2) {
      s = Surface(vec3(0.0), 0.20, 1.0, 0.0);
    } else if (part == 3) {
      s = Surface(vec3(0.020), 0.55, 0.0, 1.0);
    } else if (part == 4) {
      // Pressed paper: radial fibers and a little mottling.
      float around = atan(local.y, local.x) / TAU;
      float fiber = noise3(vec3(around * 6.0, x * 2.5, 0.61));
      s = Surface(vec3(0.075, 0.07, 0.065) * (0.7 + 0.35 * fiber + 0.25 * mottle), 0.62, 0.0, 0.2);
    } else if (part == 5) {
      s = Surface(vec3(0.025), 0.18, 0.0, 0.0);
    } else if (part == 6) {
      s = Surface(vec3(0.06, 0.058, 0.055), 0.72, 0.0, 1.0);
    } else if (part == 7) {
      s = Surface(vec3(0.015), 0.20, 0.0, 0.0);
    } else if (part == 8) {
      s = Surface(vec3(0.006), 0.7, 0.0, 0.0);
    } else {
      s.albedo *= 0.8 + 0.4 * mottle;
    }
    return s;
  }

  // Walnut veneer, its grain running up the sides and front to back on top.
  Surface veneer(vec3 p, vec3 n) {
    vec2 g = abs(n.x) > 0.5 ? vec2(p.z, p.y) : vec2(p.x, p.z);
    float warp = noise3(vec3(g.x * 4.0, g.y * 0.5, 0.13));
    float rings = 0.5 + 0.5 * sin(g.x * 140.0 + warp * 18.0);
    float fleck = noise3(vec3(g.x * 30.0, g.y * 2.0, 0.71));
    vec3 wood = vec3(0.10, 0.058, 0.032) * (0.6 + 0.3 * rings + 0.35 * fleck);
    return Surface(wood, 0.30 + 0.1 * fleck, 0.0, 0.0);
  }

  // Light the key light leaves in the air along the ray, which falls off
  // with distance from the light like the light itself.
  float airGlow(vec3 o, vec3 d, float t, vec3 source) {
    vec3 q = o - source;
    float b = dot(d, q);
    float h = sqrt(max(dot(q, q) - b * b, 1e-4));
    return (atan((t + b) / h) - atan(b / h)) / h;
  }

  void main() {
    vec2 at = (vUv * 2.0 - 1.0) * vec2(uResolution.x / uResolution.y, 1.0);
    vec3 o = uCamPos;
    vec3 d = normalize(uCamForward * uLens.x + uCamRight * at.x + uCamUp * at.y);
    vec3 v = -d;

    vec3 light = vec3(0.0);
    float t = 8.0;
    float tBody;
    bool hitBody = traceBody(o, d, tBody);
    float tFloor = d.y < -1e-4 ? -o.y / d.y : 1e9;

    if (hitBody && tBody < tFloor) {
      t = tBody;
      vec3 p = o + d * t;
      vec3 n = bodyNormal(p);
      if (n.z > 0.9 && p.y > BASE + 0.005) {
        // The front: the drivers, each moving with its own band. A cone that
        // moved during the frame is drawn at each place it went, weighted by
        // how long it stayed there, like a camera's shutter.
        vec2 b0 = vec2(p.x, p.y - BASE);
        float margin = 0.02 + RELIEF_TOP * length(d.xy / d.z);
        if (plainFront(b0, margin)) {
          Surface s = frontSurface(0, b0, 2.0);
          light = lit(p, vec3(0.0, 0.0, 1.0), v, s, 1.0, 1.0);
        } else {
          vec3 rest = vec3(
            (uTravel[0].x + uTravel[0].y) * 0.5,
            (uTravel[1].x + uTravel[1].y) * 0.5,
            (uTravel[2].x + uTravel[2].y) * 0.5);
          int driver = driverAt(b0);
          int taps = 1;
          if (driver >= 0 && uTravel[driver].y - uTravel[driver].x > 0.0004) taps = TAPS;
          // March once to the cones at the middle of their travel, then slide
          // that hit to each place they went.
          t = marchRelief(o, d, rest);
          vec3 hit = o + d * t;
          float keyShade = reliefShadow(hit, normalize(uKeyPos - hit), rest);
          vec2 local;
          float x;
          Surface s = frontSurface(partAt(vec2(hit.x, hit.y - BASE), local, x), local, x);
          light = vec3(0.0);
          float total = 0.0;
          for (int k = 0; k < TAPS; k++) {
            if (k >= taps) break;
            float weight = taps == 1 ? 1.0 : uDwell[driver * TAPS + k];
            if (weight < 0.04) continue;
            float share = (float(k) + 0.5) / float(TAPS);
            vec3 e = taps == 1 ? rest : vec3(
              mix(uTravel[0].x, uTravel[0].y, share),
              mix(uTravel[1].x, uTravel[1].y, share),
              mix(uTravel[2].x, uTravel[2].y, share));
            float tk = t;
            for (int i = 0; i < 3; i++) {
              vec3 q = o + d * tk;
              tk -= (q.z - FRONT - relief(vec2(q.x, q.y - BASE), e)) / d.z;
            }
            vec3 q = o + d * tk;
            vec2 b = vec2(q.x, q.y - BASE);
            float depth = relief(b, e);
            const float dh = 0.0008;
            vec3 normal = normalize(vec3(
              depth - relief(b + vec2(dh, 0.0), e),
              depth - relief(b + vec2(0.0, dh), e),
              dh));
            // Deep inside a driver less of the room's light gets in.
            float ao = mix(0.25, 1.0, smoothstep(-0.06, 0.0, depth));
            light += lit(q, normal, v, s, keyShade, ao) * weight;
            total += weight;
          }
          light /= max(total, 1e-3);
        }
      } else {
        // The plinth is dark metal, the back plain, and the rest walnut.
        Surface s = veneer(p, n);
        if (p.y < BASE + 0.001) s = Surface(vec3(0.02), 0.35, 1.0, 0.0);
        else if (n.z < -0.5) s = Surface(vec3(0.02), 0.5, 0.0, 0.0);
        vec3 l = uKeyPos - p;
        float shade = bodyShadow(p + n * 0.002, normalize(l), length(l));
        light = lit(p, n, v, s, shade, 1.0);
      }
    } else if (tFloor < 1e8) {
      t = tFloor;
      vec3 p = o + d * t;
      vec3 n = vec3(0.0, 1.0, 0.0);
      float grain = noise3(vec3(p.xz * 2.7, 0.21));
      Surface s = Surface(vec3(0.022) * (0.75 + 0.5 * grain), 0.40, 0.0, 0.0);
      vec3 l = uKeyPos - p;
      float shade = bodyShadow(p + n * 0.002, normalize(l), length(l));
      float ao = 0.3 + 0.7 * smoothstep(0.0, 0.12, body(p));
      light = lit(p, n, v, s, shade * ao, ao);
    }

    light += uKeyColor * airGlow(o, d, min(t, 8.0), uKeyPos) * 0.00025;
    gl_FragColor = vec4(light, blurAt(t));
  }
`;

/**
 * Dust in the air in front of the speaker, seen where the key light catches
 * it. The subwoofer and its port push it away as far as the cone travels.
 */
export const speakerDustVertex = /* glsl */ `
  ${common}
  attribute vec4 seed;
  varying vec3 vLight;
  varying float vBokeh;

  // Forward-scattering dust: brightest looking toward the light.
  float phase(float c) {
    const float g = 0.45;
    return (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * c, 1.5) / (4.0 * PI);
  }

  void main() {
    vec3 p = vec3(mix(-0.45, 0.45, seed.x), mix(0.03, 1.2, seed.y), FRONT + 0.012 + pow(seed.z, 1.4) * 0.7);
    vec3 drift = vec3(
      noise3(p * 1.3 + vec3(uTime * 0.011, 0.0, 0.0)),
      noise3(p * 1.3 + vec3(0.37, uTime * 0.008, 0.0)),
      noise3(p * 1.3 + vec3(0.71, 0.0, uTime * 0.009))) - 0.5;
    p += drift * 0.14;
    // Pushed out from the subwoofer's cone and the port, only as hard as the
    // subwoofer is moving.
    vec3 fromSub = p - vec3(SUB.x, SUB.y + BASE, FRONT - 0.03);
    vec3 fromPort = p - vec3(PORT.x, PORT.y + BASE, FRONT);
    float nearSub = exp(-dot(fromSub, fromSub) / 0.05);
    float nearPort = exp(-dot(fromPort, fromPort) / 0.015);
    p += normalize(fromSub) * uAir * 0.05 * nearSub + vec3(0.0, 0.0, 1.0) * uAir * 0.07 * nearPort;
    p.z = max(p.z, FRONT + 0.006);
    p.y = max(p.y, 0.004);

    vec3 rel = p - uCamPos;
    float z = dot(rel, uCamForward);
    if (z < 0.08) {
      gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
      gl_PointSize = 1.0;
      return;
    }
    vec3 view = rel / length(rel);
    vec3 toKey = uKeyPos - p;
    vec3 toRim = uRimPos - p;
    float keyD2 = dot(toKey, toKey);
    float rimD2 = dot(toRim, toRim);
    vec3 light = uKeyColor / keyD2 * phase(dot(view, toKey * inversesqrt(keyD2)))
      + uRimColor / rimD2 * phase(dot(view, toRim * inversesqrt(rimD2)));
    light *= 0.4 + 0.6 * seed.w;

    float height = uResolution.y;
    float radius = 0.0007 * (0.6 + 0.8 * seed.w);
    float sharp = 2.0 * radius * uLens.x / z * height * 0.5;
    float blur = abs(blurAt(z)) * height * 2.0;
    float drawn = clamp(sqrt(sharp * sharp + blur * blur), 1.4, 60.0);
    // The same light spread over a wider disc.
    vLight = light * 0.15 * max(sharp * sharp, 1.0) / (drawn * drawn);
    vBokeh = smoothstep(4.0, 12.0, drawn);
    gl_PointSize = drawn;
    vec2 ndc = vec2(dot(rel, uCamRight), dot(rel, uCamUp)) * uLens.x / z;
    ndc.x *= uResolution.y / uResolution.x;
    gl_Position = vec4(ndc, 0.0, 1.0);
  }
`;

/**
 * Depth of field, at half size: each pixel gathers the picture around it as
 * far as its own blur reaches.
 */
export const speakerBlurFragment = /* glsl */ `
  precision highp float;
  varying vec2 vUv;
  uniform vec2 uResolution;
  uniform sampler2D uPicture;

  const int MOST_TAPS = 16;

  void main() {
    vec4 center = textureLod(uPicture, vUv, 0.0);
    float height = uResolution.y;
    float radius = abs(center.a) * height;
    vec3 sum = center.rgb;
    float total = 1.0;
    // Enough taps to cover the disc without gaps, and no more.
    int taps = int(clamp(ceil(radius * radius * 0.25), 6.0, float(MOST_TAPS)));
    float count = float(taps);
    // A fixed turn per pixel breaks up the rings without crawling.
    float turn = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) * 6.2831853;
    for (int i = 0; i < MOST_TAPS; i++) {
      if (i >= taps) break;
      float r = sqrt((float(i) + 0.5) / count) * radius;
      float a = float(i) * 2.39996323 + turn;
      vec4 tap = textureLod(uPicture, vUv + vec2(cos(a), sin(a)) * r / uResolution, 0.0);
      // Something behind this pixel can't blur over it by more than this
      // pixel's own blur; something in front spreads as far as its own.
      float reach = tap.a > center.a ? min(abs(tap.a), abs(center.a)) : abs(tap.a);
      float weight = clamp(reach * height - r + 1.0, 0.0, 1.0);
      sum += tap.rgb * weight;
      total += weight;
    }
    gl_FragColor = vec4(sum / total, center.a);
  }
`;

/**
 * The finished picture: sharp where it is in focus and blurred where it
 * isn't, plus bloom, graded like film.
 */
export const speakerGradeFragment = /* glsl */ `
  precision highp float;
  varying vec2 vUv;
  uniform vec2 uResolution;
  uniform float uTime;
  uniform sampler2D uPicture;
  uniform sampler2D uBlur;
  uniform sampler2D uBloom;
  ${filmGrade}

  void main() {
    vec4 sharp = textureLod(uPicture, vUv, 0.0);
    vec3 blurred = textureLod(uBlur, vUv, 0.0).rgb;
    float radius = abs(sharp.a) * uResolution.y;
    vec3 light = mix(sharp.rgb, blurred, smoothstep(0.6, 2.2, radius));
    light += textureLod(uBloom, vUv, 0.0).rgb;
    vec2 c = (vUv - 0.5) * vec2(uResolution.x / max(uResolution.y, 1.0), 1.0);
    light *= 1.0 - 0.35 * smoothstep(0.4, 1.1, length(c));
    gl_FragColor = vec4(develop(light, gl_FragCoord.xy, uTime), 1.0);
    #include <colorspace_fragment>
  }
`;
