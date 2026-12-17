import { sceneLighting } from "./cinematicShaders";

/**
 * 2D side-view X-ray cross-section of a 3-way speaker tower (tweeter, woofer,
 * and subwoofer) inside a braced, ported enclosure with a passive crossover.
 *
 * The cabinet, internal bracing, bass-reflex port, crossover components,
 * magnets, yokes, and cast baskets stay razor-sharp in radiographic X-ray
 * vision while each driver's moving assembly blurs back and forth horizontally
 * according to its frequency band (highs/hi-hats for the tweeter, mids for the
 * woofer, and sub-bass/kicks for the subwoofer).
 */
export const speakerXrayFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;

  const float BAFFLE_X = 0.155;
  const float TW_Y = 0.305;
  const float MID_Y = 0.100;
  const float SUB_Y = -0.192;
  const float MID_SCALE = 0.58;
  const float SUB_SCALE = 0.94;

  float sdBox(vec2 p, vec2 b) {
    vec2 q = abs(p) - b;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0);
  }

  float sdRoundedBox(vec2 p, vec2 b, float r) {
    return sdBox(p, b - r) - r;
  }

  float sdSegment(vec2 p, vec2 a, vec2 b) {
    vec2 pa = p - a;
    vec2 ba = b - a;
    float h = clamp(dot(pa, ba) / max(dot(ba, ba), 0.00001), 0.0, 1.0);
    return length(pa - ba * h);
  }

  // Radiographic X-ray layer: translucent density fill + crisp bright wall edge.
  vec2 xrayShape(float d, float edgeWidth, float fillDensity, float px) {
    float aa = max(px * 1.15, 0.00075);
    float inside = 1.0 - smoothstep(-aa, aa, d);
    float edge = 1.0 - smoothstep(edgeWidth, edgeWidth + aa * 1.4, abs(d));
    float innerRim = inside * exp(d * 75.0) * 0.42;
    return vec2(inside * fillDensity, edge + innerRim);
  }

  // Shared cone profile helper in local driver coordinates (baffle at lx = 0).
  float coneX(float ay, float rInner, float rOuter, float xNeck, float xRim) {
    float t = clamp((ay - rInner) / (rOuter - rInner), 0.0, 1.0);
    return xNeck + (xRim - xNeck) * mix(t, t * t * (1.35 - 0.35 * t), 0.26);
  }

  // Generic moving cone driver (used for both the woofer and subwoofer at different scales).
  // Local coordinates: lx = 0 is the front baffle plane, ly = 0 is the driver axis.
  vec3 evalConeDriverMoving(
    vec2 lp,
    float dx,
    float drive,
    float s,
    float px,
    bool hasLead
  ) {
    float ay = abs(lp.y);
    float fill = 0.0;
    float edge = 0.0;
    float heat = 0.0;

    float rCoil = 0.044 * s;
    float rConeRim = 0.138 * s;
    float rGasket = 0.160 * s;
    float rSpiderOut = 0.100 * s;
    float xNeck = -0.110 * s;
    float xRim = 0.002 * s;
    float xFormerRear = -0.222 * s;

    // 1. Voice coil former (cylindrical bobbin sliding in the magnetic air gap).
    float fMin = xFormerRear + dx;
    float fMax = xNeck + dx;
    float fMid = 0.5 * (fMin + fMax);
    float fHalfW = 0.5 * (fMax - fMin);
    float dFormer = sdRoundedBox(
      vec2(lp.x - fMid, ay - rCoil),
      vec2(fHalfW, 0.0024 * s),
      0.0007 * s
    );
    vec2 fX = xrayShape(dFormer, 0.0011 * s, 0.28, px);
    fill += fX.x;
    edge += fX.y * 0.90;

    // Subtle cylindrical X-ray body through the hollow former.
    float dFormerBody = sdBox(vec2(lp.x - fMid, ay), vec2(fHalfW, rCoil - 0.0015 * s));
    float fCyl = 1.0 - smoothstep(-0.0015, 0.0015, dFormerBody);
    fill += fCyl * (0.028 + 0.022 * pow(ay / max(rCoil, 0.001), 2.0));

    // 2. Wound copper voice coil inside the magnetic gap.
    float cMin = -0.210 * s + dx;
    float cMax = -0.150 * s + dx;
    float cMid = 0.5 * (cMin + cMax);
    float cHalfW = 0.5 * (cMax - cMin);
    float dCoil = sdRoundedBox(
      vec2(lp.x - cMid, ay - (rCoil + 0.0015 * s)),
      vec2(cHalfW, 0.0038 * s),
      0.0009 * s
    );
    vec2 cX = xrayShape(dCoil, 0.0011 * s, 0.56, px);
    float windings = 0.65 + 0.35 * sin((lp.x - dx) * (760.0 / s));
    fill += cX.x * windings;
    edge += cX.y * 1.08;
    float dCoilCyl = sdBox(vec2(lp.x - cMid, ay), vec2(cHalfW, rCoil - 0.002 * s));
    float cTurns = (1.0 - smoothstep(-0.0015, 0.0015, dCoilCyl))
      * (0.5 + 0.5 * sin((lp.x - dx) * (760.0 / s)));
    fill += cTurns * 0.05;
    heat += (cX.x * (0.7 + 0.3 * windings) + cX.y * 0.55 + cTurns * 0.22)
      * (0.30 + drive * 1.15);

    // 3. Corrugated spider anchored to basket at ay = rSpiderOut, moving at ay = rCoil.
    if (ay > rCoil * 0.85 && ay < rSpiderOut * 1.08) {
      float t = clamp((ay - rCoil) / (rSpiderOut - rCoil), 0.0, 1.0);
      float pleats = 5.0 * TAU;
      float amp = 0.0052 * s * (1.0 - 0.30 * abs(t - 0.5));
      float spX = xNeck + dx * (1.0 - t) + sin(t * pleats) * amp;
      float dxdt = -dx + cos(t * pleats) * pleats * amp;
      float dxdy = dxdt / (rSpiderOut - rCoil);
      float dSpider = abs(lp.x - spX) / sqrt(1.0 + dxdy * dxdy);
      float mask = smoothstep(rCoil - 0.003, rCoil + 0.002, ay)
        * (1.0 - smoothstep(rSpiderOut - 0.002, rSpiderOut + 0.003, ay));
      float spLine = (1.0 - smoothstep(0.0015 * s, 0.0032 * s, dSpider)) * mask;
      fill += spLine * 0.22;
      edge += spLine * 0.85;
    }

    // 4. Flared speaker cone (diaphragm).
    if (ay > rCoil * 0.85 && ay < rConeRim * 1.06) {
      float cx1 = coneX(ay, rCoil, rConeRim, xNeck, xRim) + dx;
      float cx2 = coneX(ay + 0.0015, rCoil, rConeRim, xNeck, xRim) + dx;
      float slope = (cx2 - cx1) / 0.0015;
      float dCone = abs(lp.x - cx1) / sqrt(1.0 + slope * slope) - 0.0024 * s;
      float mask = smoothstep(rCoil - 0.003, rCoil + 0.002, ay)
        * (1.0 - smoothstep(rConeRim - 0.002, rConeRim + 0.003, ay));
      vec2 coneXray = xrayShape(dCone, 0.0013 * s, 0.36, px);
      fill += coneXray.x * mask;
      edge += coneXray.y * mask * 1.15;
    }

    // Translucent X-ray chord fill through the hollow circular cone body.
    if (ay < rConeRim) {
      float rear = coneX(max(ay, rCoil), rCoil, rConeRim, xNeck, xRim) + dx;
      float front = xRim + dx;
      float inCone = smoothstep(rear - 0.003, rear + 0.004, lp.x)
        * (1.0 - smoothstep(front - 0.005, front + 0.003, lp.x));
      float chord = sqrt(max(0.0, 1.0 - pow(ay / (rConeRim + 0.002), 2.0)));
      float weave = 0.88 + 0.12 * sin(lp.x * 240.0 - ay * 150.0);
      fill += inCone * (0.036 + 0.028 * (1.0 - chord)) * weave;
    }

    // 5. Convex dust cap sealing the center of the cone.
    float capR = 0.055 * s;
    float capBase = coneX(capR, rCoil, rConeRim, xNeck, xRim) + dx;
    float capApex = -0.062 * s + dx;
    if (ay < capR + 0.008) {
      float u = clamp(ay / capR, 0.0, 1.0);
      float cX = capApex - (capApex - capBase) * (u * u);
      float dxdy = -2.0 * (capApex - capBase) * u / capR;
      float dCap = abs(lp.x - cX) / sqrt(1.0 + dxdy * dxdy) - 0.0020 * s;
      float mask = 1.0 - smoothstep(capR - 0.002, capR + 0.003, ay);
      vec2 capXray = xrayShape(dCap, 0.0012 * s, 0.32, px);
      fill += capXray.x * mask;
      edge += capXray.y * mask * 1.08;
    }

    // 6. Half-roll rubber surround bridging moving cone rim to stationary gasket.
    if (ay > rConeRim - 0.006 && ay < rGasket + 0.006) {
      float u = clamp((ay - rConeRim) / (rGasket - rConeRim), 0.0, 1.0);
      float sn = 2.0 * u - 1.0;
      float rollDepth = 0.014 * s * (1.0 - min(abs(dx) * (4.5 / s), 0.32));
      float sx1 = xRim + dx * (1.0 - u) + sqrt(max(0.0, 1.0 - sn * sn)) * rollDepth;
      float u2 = clamp((ay + 0.001 - rConeRim) / (rGasket - rConeRim), 0.0, 1.0);
      float sn2 = 2.0 * u2 - 1.0;
      float sx2 = xRim + dx * (1.0 - u2) + sqrt(max(0.0, 1.0 - sn2 * sn2)) * rollDepth;
      float slope = (sx2 - sx1) / 0.001;
      float dSurr = abs(lp.x - sx1) / sqrt(1.0 + slope * slope) - 0.0030 * s;
      float mask = smoothstep(rConeRim - 0.002, rConeRim + 0.002, ay)
        * (1.0 - smoothstep(rGasket - 0.002, rGasket + 0.002, ay));
      vec2 surrX = xrayShape(dSurr, 0.0013 * s, 0.40, px);
      fill += surrX.x * mask;
      edge += surrX.y * mask * 1.05;
    }

    // 7. Braided tinsel lead on the subwoofer flexing from lower terminal to cone underside.
    if (hasLead && lp.y < -0.05 * s && lp.y > -0.12 * s && lp.x > -0.16 * s && lp.x < 0.0) {
      vec2 a = vec2(-0.125 * s, -0.098 * s);
      vec2 b = vec2(-0.080 * s + dx, -0.068 * s);
      vec2 mid = 0.5 * (a + b) + vec2(-0.008 * s + dx * 0.25, -0.012 * s);
      float dLead = min(sdSegment(lp, a, mid), sdSegment(lp, mid, b)) - 0.0014 * s;
      vec2 lX = xrayShape(dLead, 0.0009 * s, 0.30, px);
      fill += lX.x;
      edge += lX.y * 0.80;
    }

    return vec3(fill, edge, heat);
  }

  // Static motor & basket for a cone driver (woofer or subwoofer).
  vec3 evalConeDriverStatic(
    vec2 lp,
    float drive,
    float s,
    bool doubleMagnet,
    bool ventedPole,
    float px
  ) {
    float ay = abs(lp.y);
    float fill = 0.0;
    float edge = 0.0;
    float flux = 0.0;

    float rBore = ventedPole ? 0.014 * s : 0.0;
    float rPole = 0.036 * s;
    float rGapOut = 0.052 * s;
    float rMagOut = doubleMagnet ? 0.110 * s : 0.088 * s;

    float xBackLeft = doubleMagnet ? -0.320 * s : -0.275 * s;
    float xBackRight = doubleMagnet ? -0.282 * s : -0.244 * s;
    float xTopLeft = -0.194 * s;
    float xTopRight = -0.162 * s;

    // 1. Steel T-yoke (back plate + central pole piece, optionally vented down the center).
    float backMidY = 0.5 * (rBore + rMagOut * 0.84);
    float backHalfH = 0.5 * (rMagOut * 0.84 - rBore);
    float dBack = sdRoundedBox(
      vec2(lp.x - 0.5 * (xBackLeft + xBackRight), ay - backMidY),
      vec2(0.5 * (xBackRight - xBackLeft), backHalfH),
      0.003 * s
    );
    float poleMidY = 0.5 * (rBore + rPole);
    float poleHalfH = 0.5 * (rPole - rBore);
    float poleRight = -0.138 * s;
    float dPole = sdRoundedBox(
      vec2(lp.x - 0.5 * (xBackRight - 0.006 * s + poleRight), ay - poleMidY),
      vec2(0.5 * (poleRight - (xBackRight - 0.006 * s)), poleHalfH),
      0.0025 * s
    );
    float dYoke = min(dBack, dPole);
    vec2 yokeX = xrayShape(dYoke, 0.0013 * s, 0.50, px);
    float steelGrain = 0.92 + 0.08 * sin(lp.y * 520.0);
    fill += yokeX.x * steelGrain;
    edge += yokeX.y * 1.12;
    if (ventedPole) {
      float dBore = sdSegment(vec2(lp.x, ay), vec2(xBackLeft, rBore), vec2(poleRight, rBore));
      edge += (1.0 - smoothstep(0.0010, 0.0024, dBore)) * 0.72;
    }

    // 2. Ferrite ring magnet(s) (single stack on woofer, double-stacked on subwoofer).
    float magMidY = 0.5 * (rGapOut - 0.006 * s + rMagOut);
    float magHalfH = 0.5 * (rMagOut - (rGapOut - 0.006 * s));
    float dMagnets;
    if (doubleMagnet) {
      float seam = 0.5 * (xBackRight + xTopLeft);
      float w = 0.5 * (seam - xBackRight) - 0.0012 * s;
      float dM1 = sdRoundedBox(
        vec2(lp.x - (xBackRight + w + 0.0006 * s), ay - magMidY),
        vec2(w, magHalfH),
        0.003 * s
      );
      float dM2 = sdRoundedBox(
        vec2(lp.x - (seam + w + 0.0012 * s), ay - magMidY),
        vec2(w, magHalfH),
        0.003 * s
      );
      dMagnets = min(dM1, dM2);
    } else {
      dMagnets = sdRoundedBox(
        vec2(lp.x - 0.5 * (xBackRight + xTopLeft), ay - magMidY),
        vec2(0.5 * (xTopLeft - xBackRight) - 0.001 * s, magHalfH),
        0.003 * s
      );
    }
    vec2 magX = xrayShape(dMagnets, 0.0014 * s, 0.70, px);
    float ferriteGrain = 0.90 + 0.10 * hash(floor(lp * 320.0));
    fill += magX.x * ferriteGrain;
    edge += magX.y * 1.22;

    // 3. Front top plate (steel) forming the magnetic air gap around the voice coil.
    float topOut = rMagOut * 0.88;
    float dTop = sdRoundedBox(
      vec2(lp.x - 0.5 * (xTopLeft + xTopRight), ay - 0.5 * (rGapOut + topOut)),
      vec2(0.5 * (xTopRight - xTopLeft), 0.5 * (topOut - rGapOut)),
      0.003 * s
    );
    vec2 topX = xrayShape(dTop, 0.0013 * s, 0.54, px);
    fill += topX.x * steelGrain;
    edge += topX.y * 1.15;

    // 4. Magnetic flux field arching across the air gap.
    if (lp.x > xTopLeft - 0.005 * s && lp.x < xTopRight + 0.008 * s && ay > rPole && ay < rGapOut + 0.004 * s) {
      float gx = (lp.x - 0.5 * (xTopLeft + xTopRight)) / (0.020 * s);
      float gy = (ay - 0.5 * (rPole + rGapOut)) / (0.008 * s);
      float fieldWave = 0.5 + 0.5 * sin(lp.x * 360.0 - uTime * 4.0);
      flux += exp(-gx * gx * 1.3 - gy * gy * 1.6) * (0.28 + 0.72 * fieldWave) * (0.30 + drive * 0.95);
    }

    // 5. Cast aluminum basket tapering from top plate to outer mounting flange.
    vec2 b0 = vec2(xTopRight, topOut * 0.86);
    vec2 b1 = vec2(-0.110 * s, 0.102 * s);
    vec2 b2 = vec2(-0.002 * s, 0.168 * s);
    float dArm1 = sdSegment(vec2(lp.x, ay), b0, b1) - 0.0046 * s;
    float dArm2 = sdSegment(vec2(lp.x, ay), b1, b2) - 0.0046 * s;
    float dStrut = sdSegment(vec2(lp.x, ay), vec2(xTopRight + 0.004 * s, rGapOut + 0.010 * s), vec2(-0.006 * s, 0.152 * s)) - 0.0022 * s;
    float dBasket = min(min(dArm1, dArm2), dStrut);
    vec2 basketX = xrayShape(dBasket, 0.0012 * s, 0.34, px);
    fill += basketX.x;
    edge += basketX.y * 1.02;

    // 6. Outer mounting flange & bolt at the front baffle.
    float dFlange = sdRoundedBox(
      vec2(lp.x - 0.003 * s, ay - 0.172 * s),
      vec2(0.012 * s, 0.013 * s),
      0.0022 * s
    );
    vec2 flX = xrayShape(dFlange, 0.0012 * s, 0.48, px);
    fill += flX.x;
    edge += flX.y * 1.06;

    float dBolt = sdRoundedBox(
      vec2(lp.x - 0.001 * s, ay - 0.174 * s),
      vec2(0.016 * s, 0.0030 * s),
      0.0008 * s
    );
    vec2 boltX = xrayShape(dBolt, 0.0009 * s, 0.65, px);
    fill += boltX.x * 0.65;
    edge += boltX.y * 0.90;

    // 7. Terminal block on the lower basket strut.
    float dTerm = sdRoundedBox(lp - vec2(-0.135 * s, -0.104 * s), vec2(0.013 * s, 0.008 * s), 0.0018 * s);
    vec2 termX = xrayShape(dTerm, 0.0010 * s, 0.44, px);
    fill += termX.x;
    edge += termX.y * 0.85;

    return vec3(fill, edge, flux);
  }

  // Soft-dome tweeter moving assembly (local coordinates: lx = 0 at front baffle, ly = 0 on axis).
  vec3 evalTweeterMoving(vec2 lp, float dx, float drive, float px) {
    float ay = abs(lp.y);
    float fill = 0.0;
    float edge = 0.0;
    float heat = 0.0;

    // 1. Tiny voice coil former & fine copper windings.
    float rCoil = 0.022;
    float dFormer = sdRoundedBox(
      vec2(lp.x - (-0.044 + dx), ay - rCoil),
      vec2(0.018, 0.0016),
      0.0005
    );
    vec2 fX = xrayShape(dFormer, 0.0009, 0.30, px);
    fill += fX.x;
    edge += fX.y * 0.92;

    float dCoil = sdRoundedBox(
      vec2(lp.x - (-0.048 + dx), ay - (rCoil + 0.001)),
      vec2(0.011, 0.0024),
      0.0006
    );
    vec2 cX = xrayShape(dCoil, 0.0009, 0.58, px);
    float turns = 0.65 + 0.35 * sin((lp.x - dx) * 1100.0);
    fill += cX.x * turns;
    edge += cX.y * 1.10;
    heat += (cX.x + cX.y * 0.55) * (0.30 + drive * 1.25);

    // 2. Convex silk/titanium dome diaphragm bulging rightward.
    float domeR = 0.024;
    if (ay < domeR + 0.005) {
      float u = clamp(ay / domeR, 0.0, 1.0);
      float apex = -0.002 + dx;
      float base = -0.026 + dx;
      float dX = apex - (apex - base) * (u * u);
      float dxdy = -2.0 * (apex - base) * u / domeR;
      float dDome = abs(lp.x - dX) / sqrt(1.0 + dxdy * dxdy) - 0.0018;
      float mask = 1.0 - smoothstep(domeR - 0.002, domeR + 0.002, ay);
      vec2 domeX = xrayShape(dDome, 0.0010, 0.36, px);
      fill += domeX.x * mask;
      edge += domeX.y * mask * 1.18;
    }

    // 3. Micro surround ring anchoring the dome edge (ay=0.024) to the faceplate (ay=0.036).
    if (ay > 0.021 && ay < 0.039) {
      float u = clamp((ay - 0.024) / (0.036 - 0.024), 0.0, 1.0);
      float sn = 2.0 * u - 1.0;
      float sx = -0.026 + dx * (1.0 - u) + sqrt(max(0.0, 1.0 - sn * sn)) * 0.0055;
      float dSurr = abs(lp.x - sx) - 0.0016;
      float mask = smoothstep(0.022, 0.025, ay) * (1.0 - smoothstep(0.035, 0.038, ay));
      vec2 sX = xrayShape(dSurr, 0.0009, 0.35, px);
      fill += sX.x * mask;
      edge += sX.y * mask * 0.95;
    }

    return vec3(fill, edge, heat);
  }

  // Static soft-dome tweeter motor, rear damping chamber, and flared waveguide faceplate.
  vec3 evalTweeterStatic(vec2 lp, float drive, float px) {
    float ay = abs(lp.y);
    float fill = 0.0;
    float edge = 0.0;
    float flux = 0.0;

    // 1. Compact neodymium/ferrite motor + steel U-cup + central pole piece.
    float dBack = sdRoundedBox(vec2(lp.x - (-0.095), ay - 0.020), vec2(0.012, 0.020), 0.0025);
    float dPole = sdRoundedBox(vec2(lp.x - (-0.062), ay - 0.008), vec2(0.024, 0.008), 0.002);
    vec2 yokeX = xrayShape(min(dBack, dPole), 0.0010, 0.52, px);
    fill += yokeX.x;
    edge += yokeX.y * 1.10;

    float dMag = sdRoundedBox(vec2(lp.x - (-0.072), ay - 0.034), vec2(0.015, 0.014), 0.0022);
    vec2 magX = xrayShape(dMag, 0.0011, 0.72, px);
    fill += magX.x;
    edge += magX.y * 1.20;

    float dTop = sdRoundedBox(vec2(lp.x - (-0.048), ay - 0.036), vec2(0.010, 0.011), 0.002);
    vec2 topX = xrayShape(dTop, 0.0010, 0.55, px);
    fill += topX.x;
    edge += topX.y * 1.12;

    // Rear acoustic damping chamber behind the tweeter motor.
    float dChamber = sdRoundedBox(vec2(lp.x - (-0.125), ay - 0.0), vec2(0.020, 0.034), 0.008);
    vec2 chX = xrayShape(dChamber, 0.0010, 0.16, px);
    fill += chX.x;
    edge += chX.y * 0.78;

    // Magnetic flux in the tweeter gap.
    if (lp.x > -0.060 && lp.x < -0.035 && ay > 0.016 && ay < 0.028) {
      float gx = (lp.x - (-0.048)) / 0.011;
      float gy = (ay - 0.022) / 0.004;
      flux += exp(-gx * gx * 1.4 - gy * gy * 1.8) * (0.35 + drive * 1.1);
    }

    // 2. Flared waveguide faceplate flush with the front baffle (ay in [0.034, 0.064]).
    if (ay > 0.031 && ay < 0.068) {
      vec2 w0 = vec2(-0.028, 0.035);
      vec2 w1 = vec2(0.012, 0.056);
      float dWaveguide = sdSegment(vec2(lp.x, ay), w0, w1) - 0.0045;
      float dFlange = sdRoundedBox(vec2(lp.x - 0.002, ay - 0.060), vec2(0.010, 0.008), 0.002);
      vec2 wgX = xrayShape(min(dWaveguide, dFlange), 0.0011, 0.44, px);
      fill += wgX.x;
      edge += wgX.y * 1.08;
    }

    return vec3(fill, edge, flux);
  }

  // Speaker cabinet enclosure, internal acoustic chamber divider, bass-reflex port,
  // passive crossover network (inductors & capacitors), and internal speaker wiring.
  vec3 evalCabinet(vec2 q, float subDrive, float px) {
    float fill = 0.0;
    float edge = 0.0;
    float glow = 0.0;

    float xLeft = -0.335;
    float xRight = BAFFLE_X + 0.012;
    float yBot = -0.432;
    float yTop = 0.410;
    float wall = 0.013;

    // 1. Outer cabinet walls (top, bottom, rear, and front baffle with cutouts for drivers & port).
    float dTopWall = sdBox(q - vec2(0.5 * (xLeft + xRight), yTop - 0.5 * wall), vec2(0.5 * (xRight - xLeft), 0.5 * wall));
    float dBotWall = sdBox(q - vec2(0.5 * (xLeft + xRight), yBot + 0.5 * wall), vec2(0.5 * (xRight - xLeft), 0.5 * wall));
    float dRearWall = sdBox(q - vec2(xLeft + 0.5 * wall, 0.5 * (yBot + yTop)), vec2(0.5 * wall, 0.5 * (yTop - yBot)));

    // Front baffle segments between cutouts (tweeter, woofer, subwoofer, port).
    float bx = BAFFLE_X + 0.002;
    float bw = 0.009;
    float dBaf1 = sdBox(q - vec2(bx, 0.386), vec2(bw, 0.018));  // above tweeter
    float dBaf2 = sdBox(q - vec2(bx, 0.222), vec2(bw, 0.017));  // tweeter to woofer
    float dBaf3 = sdBox(q - vec2(bx, -0.013), vec2(bw, 0.009)); // woofer to subwoofer
    float dBaf4 = sdBox(q - vec2(bx, -0.374), vec2(bw, 0.009)); // subwoofer to port
    float dBaf5 = sdBox(q - vec2(bx, -0.418), vec2(bw, 0.009)); // below port
    float dBaffles = min(min(dBaf1, dBaf2), min(dBaf3, min(dBaf4, dBaf5)));
    float dShell = min(min(min(dTopWall, dBotWall), dRearWall), dBaffles);
    vec2 shellX = xrayShape(dShell, 0.0014, 0.24, px);
    fill += shellX.x;
    edge += shellX.y * 0.92;

    // Faint translucent X-ray side-panel density across the cabinet interior.
    float dCabBox = sdBox(q - vec2(0.5 * (xLeft + xRight), 0.5 * (yBot + yTop)), vec2(0.5 * (xRight - xLeft), 0.5 * (yTop - yBot)));
    float inCab = 1.0 - smoothstep(-0.002, 0.002, dCabBox);
    fill += inCab * 0.022;

    // 2. Internal acoustic partition isolating the upper tweeter/woofer chamber from the subwoofer.
    float dDivider = sdBox(q - vec2(-0.095, -0.013), vec2(0.228, 0.0055));
    // Upper tweeter isolation sub-baffle.
    float dTwBrace = sdBox(q - vec2(-0.095, 0.222), vec2(0.228, 0.0045));
    vec2 braceX = xrayShape(min(dDivider, dTwBrace), 0.0011, 0.22, px);
    fill += braceX.x;
    edge += braceX.y * 0.78;

    // 3. Front-firing bass-reflex port tube at the bottom of the subwoofer chamber.
    float portY = -0.396;
    float dPortTop = sdRoundedBox(q - vec2(0.028, portY + 0.014), vec2(0.135, 0.0030), 0.001);
    float dPortBot = sdRoundedBox(q - vec2(0.028, portY - 0.014), vec2(0.135, 0.0030), 0.001);
    vec2 portX = xrayShape(min(dPortTop, dPortBot), 0.0010, 0.34, px);
    fill += portX.x;
    edge += portX.y * 0.88;
    // Subtle air-flow shimmer inside the port tube on heavy sub-bass.
    float dPortAir = sdBox(q - vec2(0.032, portY), vec2(0.132, 0.010));
    float inPort = 1.0 - smoothstep(-0.002, 0.002, dPortAir);
    glow += inPort * subDrive * (0.20 + 0.18 * sin(q.x * 75.0 - uTime * 16.0));

    // 4. Passive crossover PCB mounted on the rear wall (inductor coils + film capacitors).
    float dPcb = sdRoundedBox(q - vec2(-0.312, 0.098), vec2(0.005, 0.095), 0.0015);
    float dInd1 = sdRoundedBox(q - vec2(-0.294, 0.153), vec2(0.013, 0.022), 0.004);
    float dInd2 = sdRoundedBox(q - vec2(-0.294, 0.100), vec2(0.011, 0.018), 0.004);
    float dCap1 = sdRoundedBox(q - vec2(-0.296, 0.050), vec2(0.009, 0.018), 0.003);
    float dCap2 = sdRoundedBox(q - vec2(-0.296, 0.016), vec2(0.008, 0.011), 0.0025);
    float dXover = min(min(dPcb, min(dInd1, dInd2)), min(dCap1, dCap2));
    vec2 xoX = xrayShape(dXover, 0.0009, 0.45, px);
    fill += xoX.x;
    edge += xoX.y * 0.90;

    // Rear binding-post terminal cup on the back wall.
    float dCup = sdRoundedBox(q - vec2(xLeft - 0.003, -0.095), vec2(0.009, 0.024), 0.002);
    float dPost1 = sdRoundedBox(q - vec2(xLeft - 0.016, -0.086), vec2(0.007, 0.0035), 0.001);
    float dPost2 = sdRoundedBox(q - vec2(xLeft - 0.016, -0.104), vec2(0.007, 0.0035), 0.001);
    vec2 cupX = xrayShape(min(dCup, min(dPost1, dPost2)), 0.0009, 0.50, px);
    fill += cupX.x;
    edge += cupX.y * 0.92;

    // 5. Internal speaker wires routing from rear cup -> crossover -> drivers.
    float dW1 = sdSegment(q, vec2(-0.320, -0.095), vec2(-0.305, 0.016));
    float dW2 = sdSegment(q, vec2(-0.285, 0.172), vec2(-0.240, TW_Y));
    float dW3 = sdSegment(q, vec2(-0.240, TW_Y), vec2(BAFFLE_X - 0.145, TW_Y));
    float dW4 = sdSegment(q, vec2(-0.285, 0.098), vec2(BAFFLE_X - 0.135 * MID_SCALE, MID_Y - 0.104 * MID_SCALE));
    float dW5 = sdSegment(q, vec2(-0.285, 0.028), vec2(-0.265, SUB_Y - 0.104 * SUB_SCALE));
    float dW6 = sdSegment(q, vec2(-0.265, SUB_Y - 0.104 * SUB_SCALE), vec2(BAFFLE_X - 0.135 * SUB_SCALE, SUB_Y - 0.104 * SUB_SCALE));
    float dWires = min(min(min(dW1, dW2), min(dW3, dW4)), min(dW5, dW6));
    float wireMask = 1.0 - smoothstep(0.0012, 0.0028, dWires);
    edge += wireMask * 0.42;

    // 6. Isolation feet under the cabinet.
    float dFoot1 = sdRoundedBox(q - vec2(-0.285, yBot - 0.010), vec2(0.022, 0.010), 0.003);
    float dFoot2 = sdRoundedBox(q - vec2(0.110, yBot - 0.010), vec2(0.022, 0.010), 0.003);
    vec2 feetX = xrayShape(min(dFoot1, dFoot2), 0.0011, 0.42, px);
    fill += feetX.x;
    edge += feetX.y * 0.85;

    return vec3(fill, edge, glow);
  }

  // Band-specific acoustic pressure wavefronts radiating forward (+x) from each driver.
  float acousticWaves(
    vec2 q,
    float subRumble,
    float hit,
    float midDrive,
    float highDrive
  ) {
    if (q.x < BAFFLE_X - 0.02) return 0.0;
    float total = 0.0;

    // Subwoofer: broad low-frequency ripples + expanding kick shockwave.
    {
      vec2 d = q - vec2(BAFFLE_X - 0.04, SUB_Y);
      float r = length(d);
      float ang = atan(abs(d.y), max(d.x, 0.0001));
      float lobe = smoothstep(1.30, 0.15, ang) * smoothstep(0.06, 0.18, r);
      float fade = exp(-r * 2.1);
      float kickR = 0.14 + uKickAge * 1.15;
      float shock = exp(-abs(r - kickR) * 34.0) * uKickStrength * exp(-uKickAge * 3.8);
      float ripples = pow(0.5 + 0.5 * cos(r * 34.0 - uTime * 10.5), 4.0) * subRumble * 0.34;
      float glow = exp(-r * 7.5) * (subRumble * 0.16 + hit * 0.26);
      total += lobe * fade * (shock * 0.95 + ripples + glow);
    }

    // Woofer / midrange: tighter mid-frequency pressure waves.
    {
      vec2 d = q - vec2(BAFFLE_X - 0.02, MID_Y);
      float r = length(d);
      float ang = atan(abs(d.y), max(d.x, 0.0001));
      float lobe = smoothstep(1.15, 0.15, ang) * smoothstep(0.04, 0.12, r);
      float fade = exp(-r * 3.2);
      float ripples = pow(0.5 + 0.5 * cos(r * 52.0 - uTime * 16.0), 4.0) * midDrive * 0.30;
      total += lobe * fade * (ripples + exp(-r * 10.0) * midDrive * 0.14);
    }

    // Tweeter: fine high-frequency acoustic ripples.
    {
      vec2 d = q - vec2(BAFFLE_X, TW_Y);
      float r = length(d);
      float ang = atan(abs(d.y), max(d.x, 0.0001));
      float lobe = smoothstep(0.95, 0.12, ang) * smoothstep(0.02, 0.07, r);
      float fade = exp(-r * 4.8);
      float ripples = pow(0.5 + 0.5 * cos(r * 86.0 - uTime * 25.0), 4.0) * highDrive * 0.34;
      total += lobe * fade * (ripples + exp(-r * 14.0) * highDrive * 0.18);
    }

    return total;
  }

  // Faint radiographic viewfinder axes & ruler ticks.
  float xrayHud(vec2 p, vec2 q) {
    float subAxis = (1.0 - smoothstep(0.0008, 0.0020, abs(q.y - SUB_Y)))
      * step(0.52, fract(q.x * 24.0)) * 0.09;
    float midAxis = (1.0 - smoothstep(0.0008, 0.0020, abs(q.y - MID_Y)))
      * step(0.52, fract(q.x * 24.0)) * 0.07;
    float twAxis = (1.0 - smoothstep(0.0008, 0.0020, abs(q.y - TW_Y)))
      * step(0.52, fract(q.x * 24.0)) * 0.07;
    float tickBand = smoothstep(-0.45, -0.445, p.y) * (1.0 - smoothstep(-0.425, -0.420, p.y));
    float ticks = tickBand
      * (1.0 - smoothstep(0.001, 0.0024, abs(fract(p.x * 16.0 + 0.5) - 0.5) / 16.0))
      * 0.20;
    return subAxis + midAxis + twAxis + ticks;
  }

  void main() {
    float minDim = max(min(uResolution.x, uResolution.y), 1.0);
    vec2 p = (vUv - 0.5) * uResolution / minDim;
    // Fit the full 3-way tower comfortably between the top HUD and bottom timeline.
    vec2 q = (p - vec2(0.03, -0.015)) * 1.16;
    float px = 1.16 / minDim;

    float hit = uKickStrength * exp(-uKickAge * 16.0);

    // Band-separated driver excursions & coil drives.
    float subRumble = clamp(uSubBass * 0.62 + uBass * 0.28 + uKick * 0.42, 0.0, 1.0)
      * (0.38 + 0.62 * uBassLevel);
    float subExcursion = clamp(subRumble * 0.034 + hit * 0.018, 0.0, 0.042);
    float subDrive = clamp(subRumble * 0.85 + hit * 0.65, 0.0, 1.2);

    float midEnergy = clamp(uMids * 0.85 + uBass * 0.20 + uOnset * 0.30, 0.0, 1.0)
      * (0.35 + 0.65 * uLoudness);
    float midExcursion = clamp(midEnergy * 0.022, 0.0, 0.026);
    float midDrive = clamp(midEnergy * 1.05, 0.0, 1.1);

    float highEnergy = clamp(uHighs * 0.80 + uHiHat * 0.65, 0.0, 1.0)
      * (0.35 + 0.65 * uLoudness);
    float twExcursion = clamp(highEnergy * 0.011, 0.0, 0.014);
    float twDrive = clamp(highEnergy * 1.15, 0.0, 1.2);

    // Local coordinates for each driver (baffle plane at lx = 0).
    vec2 lpSub = vec2(q.x - BAFFLE_X, q.y - SUB_Y);
    vec2 lpMid = vec2(q.x - BAFFLE_X, q.y - MID_Y);
    vec2 lpTw  = vec2(q.x - BAFFLE_X, q.y - TW_Y);

    // Static X-ray anatomy evaluated once so the cabinet & motors stay razor-sharp.
    vec3 staticX = evalCabinet(q, subDrive, px);
    if (abs(lpSub.y) < 0.195) {
      staticX += evalConeDriverStatic(lpSub, subDrive, SUB_SCALE, true, true, px);
    }
    if (abs(lpMid.y) < 0.125) {
      staticX += evalConeDriverStatic(lpMid, midDrive, MID_SCALE, false, false, px);
    }
    if (abs(lpTw.y) < 0.085) {
      staticX += evalTweeterStatic(lpTw, twDrive, px);
    }

    // Moving assemblies evaluated with multi-tap horizontal excursion blur
    // (bounding checks ensure at most one driver's blur loop runs per pixel).
    vec3 movingX = vec3(0.0);

    // Subwoofer moving assembly (9-tap harmonic dwell blur + kick bias).
    if (abs(lpSub.y) < 0.168 && lpSub.x > -0.275 && lpSub.x < 0.080) {
      if (subExcursion < 0.0010) {
        movingX += evalConeDriverMoving(lpSub, 0.0, subDrive, SUB_SCALE, px, true);
      } else {
        float phase = sin(uTime * 47.0) * 0.14 + sin(uTime * 79.0) * 0.06;
        float bias = hit * 0.007;
        movingX +=
            evalConeDriverMoving(lpSub, bias + (-1.00 + phase * 0.25) * subExcursion, subDrive, SUB_SCALE, px, true) * 0.135
          + evalConeDriverMoving(lpSub, bias + (-0.82 + phase * 0.35) * subExcursion, subDrive, SUB_SCALE, px, true) * 0.115
          + evalConeDriverMoving(lpSub, bias + (-0.54 + phase * 0.45) * subExcursion, subDrive, SUB_SCALE, px, true) * 0.100
          + evalConeDriverMoving(lpSub, bias + (-0.25 + phase * 0.50) * subExcursion, subDrive, SUB_SCALE, px, true) * 0.095
          + evalConeDriverMoving(lpSub, bias + ( 0.00 + phase * 0.50) * subExcursion, subDrive, SUB_SCALE, px, true) * 0.110
          + evalConeDriverMoving(lpSub, bias + ( 0.25 + phase * 0.50) * subExcursion, subDrive, SUB_SCALE, px, true) * 0.095
          + evalConeDriverMoving(lpSub, bias + ( 0.54 + phase * 0.45) * subExcursion, subDrive, SUB_SCALE, px, true) * 0.100
          + evalConeDriverMoving(lpSub, bias + ( 0.82 + phase * 0.35) * subExcursion, subDrive, SUB_SCALE, px, true) * 0.115
          + evalConeDriverMoving(lpSub, bias + ( 1.00 + phase * 0.25) * subExcursion, subDrive, SUB_SCALE, px, true) * 0.135;
      }
    }

    // Woofer / midrange moving assembly (7-tap symmetric excursion blur).
    if (abs(lpMid.y) < 0.110 && lpMid.x > -0.175 && lpMid.x < 0.050) {
      if (midExcursion < 0.0008) {
        movingX += evalConeDriverMoving(lpMid, 0.0, midDrive, MID_SCALE, px, false);
      } else {
        float phase = sin(uTime * 67.0) * 0.16 + sin(uTime * 109.0) * 0.06;
        movingX +=
            evalConeDriverMoving(lpMid, (-1.00 + phase * 0.25) * midExcursion, midDrive, MID_SCALE, px, false) * 0.165
          + evalConeDriverMoving(lpMid, (-0.68 + phase * 0.40) * midExcursion, midDrive, MID_SCALE, px, false) * 0.145
          + evalConeDriverMoving(lpMid, (-0.34 + phase * 0.50) * midExcursion, midDrive, MID_SCALE, px, false) * 0.125
          + evalConeDriverMoving(lpMid, ( 0.00 + phase * 0.50) * midExcursion, midDrive, MID_SCALE, px, false) * 0.130
          + evalConeDriverMoving(lpMid, ( 0.34 + phase * 0.50) * midExcursion, midDrive, MID_SCALE, px, false) * 0.125
          + evalConeDriverMoving(lpMid, ( 0.68 + phase * 0.40) * midExcursion, midDrive, MID_SCALE, px, false) * 0.145
          + evalConeDriverMoving(lpMid, ( 1.00 + phase * 0.25) * midExcursion, midDrive, MID_SCALE, px, false) * 0.165;
      }
    }

    // Soft-dome tweeter moving assembly (7-tap high-frequency shimmer blur).
    if (abs(lpTw.y) < 0.048 && lpTw.x > -0.085 && lpTw.x < 0.032) {
      if (twExcursion < 0.0006) {
        movingX += evalTweeterMoving(lpTw, 0.0, twDrive, px);
      } else {
        float phase = sin(uTime * 97.0) * 0.18 + sin(uTime * 149.0) * 0.08;
        movingX +=
            evalTweeterMoving(lpTw, (-1.00 + phase * 0.25) * twExcursion, twDrive, px) * 0.165
          + evalTweeterMoving(lpTw, (-0.68 + phase * 0.40) * twExcursion, twDrive, px) * 0.145
          + evalTweeterMoving(lpTw, (-0.34 + phase * 0.50) * twExcursion, twDrive, px) * 0.125
          + evalTweeterMoving(lpTw, ( 0.00 + phase * 0.50) * twExcursion, twDrive, px) * 0.130
          + evalTweeterMoving(lpTw, ( 0.34 + phase * 0.50) * twExcursion, twDrive, px) * 0.125
          + evalTweeterMoving(lpTw, ( 0.68 + phase * 0.40) * twExcursion, twDrive, px) * 0.145
          + evalTweeterMoving(lpTw, ( 1.00 + phase * 0.25) * twExcursion, twDrive, px) * 0.165;
      }
    }

    // Three radiographic X-ray looks controlled by uVariants (cycles on bar interval):
    // X: Classic icy-cyan medical X-ray
    // Y: Industrial amber-gold fluoroscope
    // Z: Ultraviolet cobalt / magenta technical scan
    vec3 bgTint =
        vec3(0.012, 0.032, 0.055) * uVariants.x
      + vec3(0.038, 0.024, 0.010) * uVariants.y
      + vec3(0.018, 0.016, 0.052) * uVariants.z;

    vec3 fillColor =
        vec3(0.14, 0.58, 0.82) * uVariants.x
      + vec3(0.78, 0.50, 0.14) * uVariants.y
      + vec3(0.24, 0.42, 0.96) * uVariants.z;
    fillColor = mix(fillColor, uPrimary, 0.14);

    vec3 edgeColor =
        vec3(0.62, 0.95, 1.00) * uVariants.x
      + vec3(1.00, 0.84, 0.48) * uVariants.y
      + vec3(0.68, 0.82, 1.00) * uVariants.z;
    edgeColor = mix(edgeColor, uAccent, 0.15);

    vec3 coilColor =
        vec3(0.32, 0.94, 1.00) * uVariants.x
      + vec3(1.00, 0.44, 0.10) * uVariants.y
      + vec3(0.98, 0.24, 0.72) * uVariants.z;

    float vignette = exp(-dot(p * vec2(0.85, 1.15), p * vec2(0.85, 1.15)) * 1.45);
    float scanline = 0.96 + 0.04 * sin(gl_FragCoord.y * 1.6);
    float filmNoise = (hash(gl_FragCoord.xy + fract(uTime) * 37.0) - 0.5) * 0.018;
    vec3 light = BLACK + bgTint * (0.45 + 0.75 * vignette);

    // Combine static and blurred moving X-ray optical densities additively.
    float totalFill = staticX.x + movingX.x;
    float totalEdge = staticX.y + movingX.y;

    light += fillColor * totalFill * 0.36;
    light += edgeColor * totalEdge * 0.46;
    light += coilColor * (movingX.z * 0.52 + staticX.z * 0.42);

    // Band-separated acoustic pressure wavefronts radiating from each driver.
    float waves = acousticWaves(q, subRumble, hit, midDrive, twDrive);
    light += mix(fillColor, edgeColor, 0.5) * waves * 0.65;

    // Faint radiographic axes & ruler ticks.
    light += fillColor * xrayHud(p, q) * 0.40;

    light = max(light * scanline + filmNoise, vec3(0.0));
    gl_FragColor = vec4(film(musicStage(light, vUv)), 1.0);
    #include <colorspace_fragment>
  }
`;
