import { sceneLighting } from "./cinematicShaders";

/**
 * 2D side-view X-ray cross-section of a subwoofer driver.
 *
 * The motor assembly (vented T-yoke pole piece, stacked ferrite magnets, top
 * plate, cast basket, mounting flange, and terminals) stays razor-sharp in
 * radiographic X-ray vision while the moving assembly (voice coil former,
 * copper windings, corrugated spider, cone, dust cap, half-roll surround, and
 * tinsel lead) vibrates horizontally in a multi-tap excursion blur driven by
 * sub-bass and kicks, inspired by the tunnel scene's vibration blur.
 */
export const subwooferFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;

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
    float aa = max(px * 1.15, 0.0008);
    float inside = 1.0 - smoothstep(-aa, aa, d);
    float edge = 1.0 - smoothstep(edgeWidth, edgeWidth + aa * 1.4, abs(d));
    float innerRim = inside * exp(d * 65.0) * 0.45;
    return vec2(inside * fillDensity, edge + innerRim);
  }

  // Cone profile X coordinate for a given radial distance ay in [0.085, 0.272].
  float coneProfileX(float ay) {
    float t = clamp((ay - 0.085) / (0.272 - 0.085), 0.0, 1.0);
    // Slight exponential flare typical of stiff subwoofer diaphragms.
    return -0.045 + 0.210 * mix(t, t * t * (1.35 - 0.35 * t), 0.28);
  }

  // Moving assembly evaluated at horizontal excursion dx.
  // Returns vec3(xrayFill, xrayEdge, coilHeat).
  vec3 evalMoving(vec2 q, float dx, float coilDrive, float px) {
    float ay = abs(q.y);
    float fill = 0.0;
    float edge = 0.0;
    float heat = 0.0;

    // 1. Voice coil former (cylindrical bobbin sliding in the magnetic gap).
    float formerMinX = -0.265 + dx;
    float formerMaxX = -0.045 + dx;
    float formerMidX = 0.5 * (formerMinX + formerMaxX);
    float formerHalfW = 0.5 * (formerMaxX - formerMinX);
    float dFormerWall = sdRoundedBox(
      vec2(q.x - formerMidX, ay - 0.085),
      vec2(formerHalfW, 0.0042),
      0.0012
    );
    vec2 formerXray = xrayShape(dFormerWall, 0.0016, 0.28, px);
    fill += formerXray.x;
    edge += formerXray.y * 0.92;

    // Subtle X-ray cylindrical shell seen through the center of the former.
    float dFormerBody = sdBox(
      vec2(q.x - formerMidX, ay),
      vec2(formerHalfW, 0.083)
    );
    float formerCyl = 1.0 - smoothstep(-0.002, 0.002, dFormerBody);
    fill += formerCyl * (0.032 + 0.025 * pow(ay / 0.083, 2.0));

    // 2. Copper voice coil windings wrapped around the former inside the gap.
    float coilMinX = -0.242 + dx;
    float coilMaxX = -0.128 + dx;
    float coilMidX = 0.5 * (coilMinX + coilMaxX);
    float coilHalfW = 0.5 * (coilMaxX - coilMinX);
    float dCoil = sdRoundedBox(
      vec2(q.x - coilMidX, ay - 0.087),
      vec2(coilHalfW, 0.0068),
      0.0015
    );
    vec2 coilXray = xrayShape(dCoil, 0.0015, 0.55, px);
    float windings = 0.65 + 0.35 * sin((q.x - dx) * 460.0);
    fill += coilXray.x * windings;
    edge += coilXray.y * 1.10;
    // Copper turns seen faintly wrapping across the front/back of the cylinder.
    float dCoilCyl = sdBox(vec2(q.x - coilMidX, ay), vec2(coilHalfW, 0.081));
    float coilCylMask = 1.0 - smoothstep(-0.002, 0.002, dCoilCyl);
    float coilTurns = coilCylMask * (0.5 + 0.5 * sin((q.x - dx) * 460.0));
    fill += coilTurns * 0.055;
    heat += (coilXray.x * (0.7 + 0.3 * windings) + coilXray.y * 0.55 + coilTurns * 0.22)
      * (0.35 + coilDrive * 1.15);

    // 3. Corrugated spider (damper) anchored to basket at ay=0.195, moving at ay=0.088.
    if (ay > 0.075 && ay < 0.208) {
      float t = clamp((ay - 0.088) / (0.195 - 0.088), 0.0, 1.0);
      float spiderX = -0.045 + dx * (1.0 - t)
        + sin(t * 5.5 * TAU) * 0.010 * (1.0 - 0.30 * abs(t - 0.5));
      // Approximate perpendicular distance to the corrugated curve.
      float dxdt = -dx + cos(t * 5.5 * TAU) * 5.5 * TAU * 0.010 * (1.0 - 0.30 * abs(t - 0.5));
      float dxdy = dxdt / (0.195 - 0.088);
      float dSpider = abs(q.x - spiderX) / sqrt(1.0 + dxdy * dxdy);
      float endMask = smoothstep(0.082, 0.089, ay) * (1.0 - smoothstep(0.194, 0.200, ay));
      float spiderLine = (1.0 - smoothstep(0.0022, 0.0046, dSpider)) * endMask;
      fill += spiderLine * 0.22;
      edge += spiderLine * 0.85;
    }

    // 4. Flared speaker cone (diaphragm).
    if (ay > 0.076 && ay < 0.282) {
      float cX = coneProfileX(ay) + dx;
      // Derivative of coneProfileX with respect to ay for accurate SDF width.
      float cX2 = coneProfileX(ay + 0.002) + dx;
      float slope = (cX2 - cX) / 0.002;
      float dCone = abs(q.x - cX) / sqrt(1.0 + slope * slope) - 0.0042;
      float coneBounds = smoothstep(0.081, 0.087, ay) * (1.0 - smoothstep(0.270, 0.276, ay));
      vec2 coneXray = xrayShape(dCone, 0.0018, 0.36, px);
      fill += coneXray.x * coneBounds;
      edge += coneXray.y * coneBounds * 1.15;
    }

    // Translucent X-ray cross-section through the hollow circular cone body.
    if (ay < 0.272) {
      float rearEdge = coneProfileX(max(ay, 0.085)) + dx;
      float frontRim = 0.165 + dx;
      float inConeInterior = smoothstep(rearEdge - 0.004, rearEdge + 0.006, q.x)
        * (1.0 - smoothstep(frontRim - 0.008, frontRim + 0.004, q.x));
      // X-ray chord length through a conical shell increases toward the rim.
      float chord = sqrt(max(0.0, 1.0 - pow(ay / 0.274, 2.0)));
      float radialWeave = 0.88 + 0.12 * sin(q.x * 160.0 - ay * 110.0);
      fill += inConeInterior * (0.042 + 0.032 * (1.0 - chord)) * radialWeave;
    }

    // 5. Convex dust cap sealing the center of the cone.
    float capRadius = 0.106;
    float capBaseX = coneProfileX(capRadius) + dx;
    float capApexX = 0.046 + dx;
    if (ay < capRadius + 0.012) {
      float u = clamp(ay / capRadius, 0.0, 1.0);
      float capX = capApexX - (capApexX - capBaseX) * (u * u);
      float dxdy = -2.0 * (capApexX - capBaseX) * u / capRadius;
      float dCap = abs(q.x - capX) / sqrt(1.0 + dxdy * dxdy) - 0.0034;
      float capBounds = 1.0 - smoothstep(capRadius - 0.003, capRadius + 0.004, ay);
      vec2 capXray = xrayShape(dCap, 0.0016, 0.32, px);
      fill += capXray.x * capBounds;
      edge += capXray.y * capBounds * 1.08;
    }

    // 6. Half-roll rubber surround bridging moving cone rim (ay=0.272) to stationary gasket (ay=0.314).
    if (ay > 0.264 && ay < 0.322) {
      float u = clamp((ay - 0.272) / (0.314 - 0.272), 0.0, 1.0);
      float s = 2.0 * u - 1.0;
      float bulge = sqrt(max(0.0, 1.0 - s * s));
      // Slight flattening of the roll bulge as excursion stretches it.
      float rollDepth = 0.025 * (1.0 - min(abs(dx) * 3.2, 0.32));
      float surrX = 0.165 + dx * (1.0 - u) + bulge * rollDepth;
      float u2 = clamp((ay + 0.0012 - 0.272) / (0.314 - 0.272), 0.0, 1.0);
      float s2 = 2.0 * u2 - 1.0;
      float surrX2 = 0.165 + dx * (1.0 - u2) + sqrt(max(0.0, 1.0 - s2 * s2)) * rollDepth;
      float slope = (surrX2 - surrX) / 0.0012;
      float dSurr = abs(q.x - surrX) / sqrt(1.0 + slope * slope) - 0.0052;
      float surrBounds = smoothstep(0.268, 0.273, ay) * (1.0 - smoothstep(0.312, 0.317, ay));
      vec2 surrXray = xrayShape(dSurr, 0.0018, 0.40, px);
      fill += surrXray.x * surrBounds;
      edge += surrXray.y * surrBounds * 1.05;
    }

    // 7. Braided tinsel lead flexing from lower terminal (-0.075, -0.192) to cone neck (+0.008+dx, -0.132).
    if (q.y < -0.105 && q.y > -0.215 && q.x > -0.095 && q.x < 0.085) {
      vec2 a = vec2(-0.075, -0.192);
      vec2 b = vec2(0.008 + dx, -0.132);
      vec2 mid = 0.5 * (a + b) + vec2(-0.012 + dx * 0.25, -0.022);
      float dLead = min(sdSegment(q, a, mid), sdSegment(q, mid, b)) - 0.0022;
      vec2 leadXray = xrayShape(dLead, 0.0012, 0.30, px);
      fill += leadXray.x;
      edge += leadXray.y * 0.80;
    }

    return vec3(fill, edge, heat);
  }

  // Static structural and motor assembly (razor-sharp X-ray anatomy).
  // Returns vec3(xrayFill, xrayEdge, fluxGlow).
  vec3 evalStatic(vec2 q, float bassEnergy, float px) {
    float ay = abs(q.y);
    float fill = 0.0;
    float edge = 0.0;
    float flux = 0.0;

    // 1. Vented steel T-yoke: back plate + central pole piece with hollow cooling bore (ay < 0.028).
    float dBackPlate = sdRoundedBox(
      vec2(q.x - (-0.425), ay - 0.102),
      vec2(0.035, 0.074),
      0.006
    );
    float dPoleWall = sdRoundedBox(
      vec2(q.x - (-0.255), ay - 0.050),
      vec2(0.145, 0.022),
      0.004
    );
    // Union of back plate and pole piece around the hollow bore.
    float dYoke = min(dBackPlate, dPoleWall);
    vec2 yokeXray = xrayShape(dYoke, 0.0018, 0.52, px);
    float steelGrain = 0.92 + 0.08 * sin(q.y * 420.0);
    fill += yokeXray.x * steelGrain;
    edge += yokeXray.y * 1.15;

    // Subtle internal bevel lines showing the vented bore walls clearly.
    float dBoreLine = sdSegment(vec2(q.x, ay), vec2(-0.460, 0.028), vec2(-0.110, 0.028));
    edge += (1.0 - smoothstep(0.0014, 0.0032, dBoreLine)) * 0.75;

    // 2. Double-stacked ferrite ring magnets (high X-ray density).
    float dMagRear = sdRoundedBox(
      vec2(q.x - (-0.348), ay - 0.152),
      vec2(0.040, 0.064),
      0.005
    );
    float dMagFront = sdRoundedBox(
      vec2(q.x - (-0.262), ay - 0.152),
      vec2(0.040, 0.064),
      0.005
    );
    float dMagnets = min(dMagRear, dMagFront);
    vec2 magXray = xrayShape(dMagnets, 0.0020, 0.72, px);
    float ferriteGrain = 0.90 + 0.10 * hash(floor(q * 260.0));
    fill += magXray.x * ferriteGrain;
    edge += magXray.y * 1.25;

    // 3. Front top plate (steel) forming the upper wall of the magnetic air gap (ay = 0.098).
    float dTopPlate = sdRoundedBox(
      vec2(q.x - (-0.188), ay - 0.144),
      vec2(0.032, 0.046),
      0.005
    );
    vec2 topXray = xrayShape(dTopPlate, 0.0018, 0.56, px);
    fill += topXray.x * steelGrain;
    edge += topXray.y * 1.18;

    // 4. Magnetic flux lines arching across the air gap between pole piece and top plate.
    if (q.x > -0.228 && q.x < -0.145 && ay > 0.068 && ay < 0.104) {
      float gapX = (q.x - (-0.188)) / 0.036;
      float gapY = (ay - 0.085) / 0.014;
      float fieldWave = 0.5 + 0.5 * sin(q.x * 260.0 - uTime * 3.5);
      float env = exp(-gapX * gapX * 1.35) * exp(-gapY * gapY * 1.6);
      flux += env * (0.28 + 0.72 * fieldWave) * (0.35 + bassEnergy * 0.95);
    }

    // 5. Cast aluminum basket / frame with spider shelf and open cooling windows.
    vec2 b0 = vec2(-0.156, 0.162);
    vec2 b1 = vec2(-0.045, 0.198);
    vec2 b2 = vec2(0.158, 0.326);
    float dArm1 = sdSegment(vec2(q.x, ay), b0, b1) - 0.0085;
    float dArm2 = sdSegment(vec2(q.x, ay), b1, b2) - 0.0085;
    // Inner structural web / cooling rib seen in side-view X-ray.
    float dStrut = sdSegment(vec2(q.x, ay), vec2(-0.145, 0.125), vec2(0.150, 0.295)) - 0.0038;
    float dCrossRib = sdSegment(vec2(q.x, ay), vec2(-0.045, 0.195), vec2(0.038, 0.246)) - 0.0032;
    float dBasket = min(min(dArm1, dArm2), min(dStrut, dCrossRib));
    vec2 basketXray = xrayShape(dBasket, 0.0017, 0.34, px);
    fill += basketXray.x;
    edge += basketXray.y * 1.05;

    // 6. Outer mounting flange & rubber gasket ring.
    float dFlange = sdRoundedBox(
      vec2(q.x - 0.168, ay - 0.335),
      vec2(0.022, 0.025),
      0.004
    );
    vec2 flangeXray = xrayShape(dFlange, 0.0018, 0.48, px);
    fill += flangeXray.x;
    edge += flangeXray.y * 1.10;

    // Mounting bolt shaft passing through the flange into the baffle.
    float dBolt = sdRoundedBox(
      vec2(q.x - 0.165, ay - 0.338),
      vec2(0.028, 0.0055),
      0.0015
    );
    vec2 boltXray = xrayShape(dBolt, 0.0013, 0.65, px);
    fill += boltXray.x * 0.7;
    edge += boltXray.y * 0.95;

    // 7. Front mounting baffle / enclosure wall extending gently above and below the flange.
    if (ay > 0.354) {
      float dBaffle = sdBox(vec2(q.x - 0.154, ay - 0.49), vec2(0.018, 0.135));
      float baffleFade = 1.0 - smoothstep(0.39, 0.56, ay);
      vec2 baffleXray = xrayShape(dBaffle, 0.0016, 0.22, px);
      fill += baffleXray.x * baffleFade;
      edge += baffleXray.y * baffleFade * 0.72;
    }

    // 8. Spring terminal block on the lower basket strut.
    float dTerm = sdRoundedBox(q - vec2(-0.095, -0.205), vec2(0.024, 0.015), 0.003);
    float dPost1 = sdRoundedBox(q - vec2(-0.118, -0.214), vec2(0.010, 0.005), 0.0015);
    float dPost2 = sdRoundedBox(q - vec2(-0.118, -0.197), vec2(0.010, 0.005), 0.0015);
    float dTerminal = min(dTerm, min(dPost1, dPost2));
    vec2 termXray = xrayShape(dTerminal, 0.0014, 0.44, px);
    fill += termXray.x;
    edge += termXray.y * 0.90;

    return vec3(fill, edge, flux);
  }

  // Subtle acoustic pressure wavefronts radiating rightward from the cone face.
  float acousticWaves(vec2 q, float rumble, float hit) {
    if (q.x < 0.04) return 0.0;
    vec2 origin = vec2(0.06, 0.0);
    vec2 d = q - origin;
    float r = length(d);
    float angle = atan(abs(d.y), max(d.x, 0.0001));
    // Forward radiation lobe centered along +x.
    float lobe = smoothstep(1.25, 0.18, angle) * smoothstep(0.08, 0.22, r);
    float fade = exp(-r * 2.2);

    // Expanding kick shockwave arc.
    float kickR = 0.18 + uKickAge * 1.15;
    float shock = exp(-abs(r - kickR) * 34.0) * uKickStrength * exp(-uKickAge * 3.8);

    // Continuous sub-bass pressure ripples.
    float ripples = pow(0.5 + 0.5 * cos(r * 38.0 - uTime * 11.0), 4.0)
      * rumble * 0.32;

    // Subtle air-puff right off the cone face on hits.
    float coneGlow = exp(-r * 7.0) * (rumble * 0.18 + hit * 0.28);

    return lobe * fade * (shock * 0.95 + ripples + coneGlow);
  }

  // Faint radiographic viewfinder grid & ruler ticks around the edges.
  float xrayHud(vec2 p) {
    // Center acoustic axis dashed line.
    float axis = (1.0 - smoothstep(0.0008, 0.0022, abs(p.y + 0.015)))
      * step(0.45, fract(p.x * 22.0)) * 0.12;
    // Fine millimeter tick marks along the bottom edge of the scan frame.
    float tickBand = smoothstep(-0.43, -0.425, p.y) * (1.0 - smoothstep(-0.405, -0.400, p.y));
    float ticks = tickBand * (1.0 - smoothstep(0.001, 0.0024, abs(fract(p.x * 16.0 + 0.5) - 0.5) / 16.0)) * 0.22;
    return axis + ticks;
  }

  void main() {
    float minDim = max(min(uResolution.x, uResolution.y), 1.0);
    vec2 p = (vUv - 0.5) * uResolution / minDim;
    // Center the subwoofer with comfortable margin below the top HUD and above the timeline.
    vec2 q = (p - vec2(0.02, -0.015)) * 1.14;
    float px = 1.14 / minDim;

    float hit = uKickStrength * exp(-uKickAge * 16.0);
    // Excursion amplitude driven by sustained sub-bass and kicks, scaled by bass loudness.
    float rumble = clamp(uSubBass * 0.62 + uBass * 0.28 + uKick * 0.42, 0.0, 1.0)
      * (0.38 + 0.62 * uBassLevel);
    float excursion = clamp(rumble * 0.044 + hit * 0.024, 0.0, 0.056);
    float coilDrive = clamp(rumble * 0.85 + hit * 0.65, 0.0, 1.2);

    // Static motor & basket evaluated once so it remains crisp like an X-ray scan.
    vec3 staticX = evalStatic(q, coilDrive, px);

    // Moving driver assembly evaluated with multi-tap horizontal motion blur
    // (too fast to track at audio frequencies, so it blurs back and forth like the tunnel scene).
    vec3 movingX;
    if (excursion < 0.0012) {
      movingX = evalMoving(q, 0.0, coilDrive, px);
    } else {
      // High-frequency phase shimmer keeps the blur alive and vibrating.
      float phase = sin(uTime * 47.0) * 0.14 + sin(uTime * 79.0) * 0.06;
      // Forward kick bias right at impact before settling into symmetric oscillation.
      float bias = hit * 0.009;
      // 9-tap symmetric excursion blur with realistic harmonic dwell weighting
      // (a vibrating cone slows slightly near its forward and backward extremes).
      movingX =
          evalMoving(q, bias + (-1.00 + phase * 0.25) * excursion, coilDrive, px) * 0.135
        + evalMoving(q, bias + (-0.82 + phase * 0.35) * excursion, coilDrive, px) * 0.115
        + evalMoving(q, bias + (-0.54 + phase * 0.45) * excursion, coilDrive, px) * 0.100
        + evalMoving(q, bias + (-0.25 + phase * 0.50) * excursion, coilDrive, px) * 0.095
        + evalMoving(q, bias + ( 0.00 + phase * 0.50) * excursion, coilDrive, px) * 0.110
        + evalMoving(q, bias + ( 0.25 + phase * 0.50) * excursion, coilDrive, px) * 0.095
        + evalMoving(q, bias + ( 0.54 + phase * 0.45) * excursion, coilDrive, px) * 0.100
        + evalMoving(q, bias + ( 0.82 + phase * 0.35) * excursion, coilDrive, px) * 0.115
        + evalMoving(q, bias + ( 1.00 + phase * 0.25) * excursion, coilDrive, px) * 0.135;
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

    // Subtle radiographic lightbox background + vignette + faint scanlines.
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

    // Radiated acoustic pressure wavefronts in front of the cone.
    float waves = acousticWaves(q, rumble, hit);
    light += mix(fillColor, edgeColor, 0.5) * waves * 0.65;

    // Faint radiographic axis & ruler ticks.
    light += fillColor * xrayHud(p) * 0.40;

    light = max(light * scanline + filmNoise, vec3(0.0));
    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;
