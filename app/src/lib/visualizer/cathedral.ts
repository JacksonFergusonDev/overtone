import * as THREE from "three";
import { sceneLighting, screenVertex } from "./cinematicShaders";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { AudioLevels } from "./loudness";

/**
 * Port of `Martin - underwater cathedral.milk` from
 * `projectM-visualizer/presets-cream-of-the-crop` (`Geometric/Cathedral/`).
 *
 * Pipeline matches MilkDrop 2:
 *   1. Ping-pong warp pass (`cathedralWarpFragment`) builds recursive Gothic
 *      stone arches and fluted ribs (`stone`, `rill`) into a wrapping buffer.
 *   2. 78 depth-drifting underwater motes (`shape_1` in the preset) render on
 *      top of the warp pass into the same target.
 *   3. Composite pass (`cathedralCompFragment`) applies underwater caustic
 *      distortion, perspective tilt, surface-gradient refraction (`dz`), a
 *      chromatic-aberrated roving light orb, and backlit masonry (`mauer`).
 */

const MOTE_COUNT = 78;

export interface CathedralMotion {
  /** Roving light orb diameter (`q5`). */
  dia: number;
  /** Stone silhouette contrast (`q6`). */
  silhouette: number;
  /** Backlit masonry sweep (`q8`, signed). */
  wallSweep: number;
  /** Horizontal scroll (`q15`). */
  movX: number;
  /** Vertical scroll (`q16`). */
  movY: number;
  /** Underwater ripple strength (`q19`). */
  ripple: number;
  /** Beat counter (`index`, 0..63). */
  index: number;
  /** Slow drift direction index (`index2`, 0..2). */
  index2: number;
}

/**
 * Per-frame state machine ported from `per_frame_1..56` of
 * `Martin - underwater cathedral.milk`.
 */
export class CathedralState {
  private elapsed = 0;
  private avg = 0.5;
  private peak = 0;
  private lastBeatTime = -1;
  private index = 7;
  private index2 = 1;
  private p1 = 1;
  private p2 = 1;
  private p3 = 1;
  private dirX = 1;
  private movX = 0;
  private movY = 1.7;
  private readonly phase1 = 2.1;
  private readonly phase2 = 1.4;

  reset(): void {
    this.elapsed = 0;
    this.avg = 0.5;
    this.peak = 0;
    this.lastBeatTime = -1;
    this.index = 7;
    this.index2 = 1;
    this.p1 = 1;
    this.p2 = 1;
    this.p3 = 1;
    this.dirX = 1;
    this.movX = 0;
    this.movY = 1.7;
  }

  update(
    dt: number,
    levels: Readonly<AudioLevels>,
    beat: LiveBeatState,
    playing: boolean,
  ): CathedralMotion {
    const safeDt = Math.min(0.05, Math.max(0.001, dt));
    this.elapsed += safeDt;

    const decMed = Math.pow(0.8, 30 * safeDt);
    const decSlow = Math.pow(0.98, 30 * safeDt);

    // Map Overtone's normalized 0..1 bands into MilkDrop's ~0..2 beat scale.
    const beatLevel = playing
      ? Math.max(levels.bass, levels.mids, levels.highs) * 1.85 +
        beat.beatPulse * 0.35
      : 0.25;
    this.avg = this.avg * decSlow + beatLevel * (1 - decSlow);

    const isBeat =
      playing &&
      beatLevel > 0.2 + this.avg + this.peak &&
      this.elapsed > this.lastBeatTime + 0.2
        ? 1
        : 0;
    if (isBeat) {
      this.lastBeatTime = this.elapsed;
      this.peak = beatLevel;
      this.index = (this.index + 1) % 64;
      if (this.index === 0) {
        this.index2 = (this.index2 + 1) % 3;
      }
      if (this.index % 20 === 0) {
        this.p1 += 1;
      }
    } else {
      this.peak *= decMed;
    }

    this.p2 = decMed * this.p2 + (1 - decMed) * this.p1;
    this.p3 = decMed * this.p3 + (1 - decMed) * this.p2;
    const rott = (this.p3 * Math.PI) / 4;
    const q1 = Math.cos(rott);

    // Keep gentle horizontal drift even when index2 cycles through 0.
    const targetDirX = this.index2 === 0 ? 0.35 : this.index2;
    this.dirX = this.dirX * decMed + (1 - decMed) * targetDirX;

    const pace = playing ? 1 : 0.35;
    this.movX += 0.02 * this.dirX * safeDt * pace;
    this.movY += 0.04 * q1 * safeDt * pace;

    const kickBoost = playing ? levels.kick * 0.024 + levels.bass * 0.014 : 0;
    const dia =
      0.03 +
      0.055 * (1 + Math.sin(this.elapsed / 27 + this.phase1)) +
      kickBoost;
    const silhouette = 2.2 + Math.sin(this.elapsed / 27 + this.phase2 * 2.5);
    const wallSweep = Math.sin(this.elapsed / 16);
    const ripple = 0.0024 + (playing ? levels.highs * 0.0016 : 0);

    return {
      dia,
      silhouette,
      wallSweep,
      movX: this.movX,
      movY: this.movY,
      ripple,
      index: this.index,
      index2: this.index2,
    };
  }
}

const cathedralWarpFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;
  uniform sampler2D uPrevious;
  uniform float uReset;
  uniform vec2 uScroll;

  void main() {
    // MilkDrop uv.y = 0 at top so Gothic arches curve inward upward.
    vec2 uv = vec2(vUv.x, 1.0 - vUv.y);
    vec2 uv1 = uv - 0.5;

    // Look 1 (x): 4-tier classic nave, Look 2 (y): 6-tier high vaults,
    // Look 3 (z): 5-tier ornate crypt with tighter arch spacing.
    float iter6 = uVariants.y + uVariants.z * 0.5;
    float archSpread = 0.52 * uVariants.x + 0.78 * uVariants.y + 0.28 * uVariants.z;
    vec3 rillTint =
      vec3(0.74, 0.52, 0.34) * uVariants.x +
      vec3(0.36, 0.76, 0.68) * uVariants.y +
      vec3(0.82, 0.42, 0.72) * uVariants.z;

    float dist = 43.0 + 18.0 * iter6;
    vec2 uv3 = dist * uv1;

    float ky = clamp(0.04 - uv3.y / 40.0, 0.0, 1.0);
    float k1 = uv3.x * 0.8;

    // Recursive arch doubling ("Verdoppelung" in Martin's original shader).
    k1 -= sign(k1) * 14.0;
    k1 -= sign(k1) * 11.0;
    k1 -= sign(k1) * (2.0 + archSpread * 8.0);

    float maxIter = 4.0 + 2.0 * iter6;
    for (int n = 1; n <= 6; ++n) {
      float fn = float(n);
      float iterWeight = clamp(maxIter - fn + 1.0, 0.0, 1.0);
      k1 += iterWeight * (-16.0 * fn * sign(k1)) * ky * ky;
      ky = clamp(ky - 0.1 * iterWeight, 0.0, 1.0);
    }

    float k2 = k1;
    k1 = clamp(k1, -1.6, 1.6);
    float stone = clamp(cos(k1) - 0.1, 0.0, 1.0);
    vec3 rill = (rillTint - 0.3) * clamp(cos(8.0 * k2), 0.0, 1.0) * stone;

    // Sample previous frame with MilkDrop's bTexWrap=1 wrapping in MilkDrop Y.
    vec2 prevMuv = (uv - 0.5) * 2.0 + vec2(-uScroll.x, uScroll.y);
    vec2 prevUv = vec2(prevMuv.x, 1.0 - prevMuv.y);
    vec3 prev = texture2D(uPrevious, prevUv).rgb * (1.0 - uReset);

    vec3 ret = max(vec3(stone * 0.5), prev * 0.66) - 0.2 * rill - 0.01;
    gl_FragColor = vec4(clamp(ret, 0.0, 1.0), 1.0);
  }
`;

const cathedralCompFragment = /* glsl */ `
  ${sceneLighting}
  varying vec2 vUv;
  uniform sampler2D uCathedral;
  uniform vec2 uTexel;
  uniform vec2 uScroll;
  uniform float uDia;
  uniform float uSilhouette;
  uniform float uWallSweep;
  uniform float uRipple;

  float valueNoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    vec2 u = f * f * (3.0 - 2.0 * f);
    float a = hash(i);
    float b = hash(i + vec2(1.0, 0.0));
    float c = hash(i + vec2(0.0, 1.0));
    float d = hash(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
  }

  float lum(vec3 c) {
    return dot(c, vec3(0.299, 0.587, 0.114));
  }

  vec3 sampleVault(vec2 muv) {
    return texture2D(uCathedral, vec2(muv.x, 1.0 - muv.y)).rgb;
  }

  void main() {
    vec2 uv = vec2(vUv.x, 1.0 - vUv.y);
    float aspect = uResolution.x / max(uResolution.y, 1.0);

    // Smooth underwater caustic ripple standing in for sampler_noise_lq.
    vec2 noiseCoord = vec2(uv.x + uTime * 0.06, uv.y * 0.25 + uTime * 0.02) * 28.0;
    float noise = valueNoise(noiseCoord) * 0.65 + valueNoise(noiseCoord * 2.13) * 0.35;

    vec2 uv1 = uv - 0.5;
    uv1 += (noise - 0.5) * uRipple * 2.0;

    // Perspective tilt & chromatic dispersion per look (from rand_preset.x).
    float tilt = 0.55 * uVariants.x + 0.80 * uVariants.y - 0.48 * uVariants.z;
    float cstretch = 0.46 * uVariants.x + 0.62 * uVariants.y + 0.72 * uVariants.z;

    uv1.x /= max(0.35, uv1.y * tilt + 1.0);
    vec2 uv3 = fract(2.0 * uv1 + 0.5 + vec2(uScroll.x * 2.0, -2.0 * uScroll.y));

    vec2 hor = vec2(uTexel.x, 0.0);
    vec2 ver = vec2(0.0, uTexel.y);
    vec2 dz;
    dz.x = 2.0 * lum(sampleVault(uv3 + hor)) - 2.0 * lum(sampleVault(uv3 - hor));
    dz.y = 2.0 * lum(sampleVault(uv3 + ver)) - 2.0 * lum(sampleVault(uv3 - ver));
    vec3 ret1 = sampleVault(uv3);
    dz *= 1.5;

    vec2 pos = vec2(sin(uScroll.x * 2.0), sin(uScroll.y * 2.0)) * 0.48;
    vec2 aspectScale = vec2(mix(1.0, aspect, 0.65), 1.0);
    vec2 uv_rr = (uv1 - pos + dz * (1.0 - cstretch)) * aspectScale;
    vec2 uv_gg = (uv1 - pos + dz) * aspectScale;
    vec2 uv_bb = (uv1 - pos + dz * (1.0 + cstretch)) * aspectScale;

    float dia = max(uDia, 0.025);
    vec3 mus = vec3(
      dia / max(length(uv_rr), 0.004),
      dia / max(length(uv_gg), 0.004),
      dia / max(length(uv_bb), 0.004)
    );
    mus += 0.04;
    mus *= 0.75 + mus;

    vec3 ret = clamp(mus, 0.0, 1.0) * clamp(1.0 - uSilhouette * lum(ret1), 0.0, 1.0);

    // Backlit stone masonry ("//mauer sichtbar") sweeping in and out over time.
    vec3 wall = clamp(1.0 - 2.0 * sqrt(max(mus, vec3(0.0))), 0.0, 1.0) * ret1;
    ret += (wall * wall) / (dia * 2.0) * uWallSweep;

    // Gentle underwater atmosphere tinted subtly by the track's section palette.
    vec2 centered = (vUv - 0.5) * vec2(aspect, 1.0);
    float vignette = exp(-dot(centered * vec2(0.55, 0.85), centered * vec2(0.55, 0.85)) * 0.45);
    vec3 deepWater = mix(vec3(0.004, 0.012, 0.022), uSecondary * 0.03, 0.35);
    vec3 light = deepWater + max(ret, vec3(0.0)) * (1.15 + uLoudness * 0.25) * vignette;

    gl_FragColor = vec4(film(musicStage(light, vUv)), 1.0);
    #include <colorspace_fragment>
  }
`;

const moteVertex = /* glsl */ `
  attribute float aSize;
  attribute vec3 aColor;
  attribute float aAlpha;
  varying vec3 vColor;
  varying float vAlpha;

  void main() {
    vColor = aColor;
    vAlpha = aAlpha;
    gl_Position = vec4(position.xy, 0.0, 1.0);
    gl_PointSize = aSize;
  }
`;

const moteFragment = /* glsl */ `
  varying vec3 vColor;
  varying float vAlpha;

  void main() {
    float r = length(gl_PointCoord - 0.5) * 2.0;
    if (r > 1.0) discard;
    float falloff = smoothstep(1.0, 0.0, r);
    gl_FragColor = vec4(vColor * falloff, vAlpha * falloff);
  }
`;

export class CathedralScene {
  readonly mesh: THREE.Mesh;
  private readonly warpScene = new THREE.Scene();
  private readonly moteScene = new THREE.Scene();
  private readonly camera = new THREE.Camera();
  private readonly plane = new THREE.PlaneGeometry(2, 2);
  private readonly moteGeometry = new THREE.BufferGeometry();
  private readonly motePositions = new Float32Array(MOTE_COUNT * 3);
  private readonly moteSizes = new Float32Array(MOTE_COUNT);
  private readonly moteColors = new Float32Array(MOTE_COUNT * 3);
  private readonly moteAlphas = new Float32Array(MOTE_COUNT);
  private readonly moteMaterial: THREE.ShaderMaterial;
  private readonly warpMaterial: THREE.ShaderMaterial;
  private readonly compMaterial: THREE.ShaderMaterial;
  private readTarget: THREE.WebGLRenderTarget;
  private writeTarget: THREE.WebGLRenderTarget;
  private readonly state = new CathedralState();
  private readonly warpInputs = {
    uPrevious: { value: null as THREE.Texture | null },
    uReset: { value: 1 },
    uScroll: { value: new THREE.Vector2(0, 1.7) },
  };
  private readonly compInputs = {
    uCathedral: { value: null as THREE.Texture | null },
    uTexel: { value: new THREE.Vector2(1 / 512, 1 / 512) },
    uScroll: { value: new THREE.Vector2(0, 1.7) },
    uDia: { value: 0.13 },
    uSilhouette: { value: 2.0 },
    uWallSweep: { value: 0.3 },
    uRipple: { value: 0.0024 },
  };
  private resetPending = true;
  private lastPosition: number | null = null;
  private elapsed = 0;

  constructor(
    private readonly renderer: THREE.WebGLRenderer,
    sceneUniforms: Record<string, THREE.IUniform>,
  ) {
    const floatColor = renderer.extensions.has("EXT_color_buffer_float");
    const targetOptions: THREE.RenderTargetOptions = {
      type: floatColor ? THREE.HalfFloatType : THREE.UnsignedByteType,
      minFilter: THREE.LinearFilter,
      magFilter: THREE.LinearFilter,
      wrapS: THREE.RepeatWrapping,
      wrapT: THREE.RepeatWrapping,
      depthBuffer: false,
    };
    this.readTarget = new THREE.WebGLRenderTarget(2, 2, targetOptions);
    this.writeTarget = new THREE.WebGLRenderTarget(2, 2, targetOptions);

    this.warpMaterial = new THREE.ShaderMaterial({
      vertexShader: screenVertex,
      fragmentShader: cathedralWarpFragment,
      uniforms: { ...sceneUniforms, ...this.warpInputs },
      depthTest: false,
      depthWrite: false,
      toneMapped: false,
    });
    const warpMesh = new THREE.Mesh(this.plane, this.warpMaterial);
    warpMesh.frustumCulled = false;
    this.warpScene.add(warpMesh);

    this.moteGeometry.setAttribute(
      "position",
      new THREE.BufferAttribute(this.motePositions, 3),
    );
    this.moteGeometry.setAttribute(
      "aSize",
      new THREE.BufferAttribute(this.moteSizes, 1),
    );
    this.moteGeometry.setAttribute(
      "aColor",
      new THREE.BufferAttribute(this.moteColors, 3),
    );
    this.moteGeometry.setAttribute(
      "aAlpha",
      new THREE.BufferAttribute(this.moteAlphas, 1),
    );
    this.moteMaterial = new THREE.ShaderMaterial({
      vertexShader: moteVertex,
      fragmentShader: moteFragment,
      transparent: true,
      depthTest: false,
      depthWrite: false,
      toneMapped: false,
    });
    const motes = new THREE.Points(this.moteGeometry, this.moteMaterial);
    motes.frustumCulled = false;
    this.moteScene.add(motes);

    this.compInputs.uCathedral.value = this.readTarget.texture;
    this.compMaterial = new THREE.ShaderMaterial({
      vertexShader: screenVertex,
      fragmentShader: cathedralCompFragment,
      uniforms: { ...sceneUniforms, ...this.compInputs },
      depthTest: false,
      depthWrite: false,
      toneMapped: false,
    });
    this.mesh = new THREE.Mesh(this.plane, this.compMaterial);
    this.mesh.frustumCulled = false;
  }

  precompile(camera: THREE.Camera): void {
    this.renderer.compile(this.warpScene, this.camera);
    this.renderer.compile(this.moteScene, this.camera);
    this.renderer.compile(this.mesh, camera, this.warpScene);
  }

  resize(width: number, height: number): void {
    const scale = Math.min(0.64, 960 / Math.max(width, height));
    const w = Math.max(2, Math.round(width * scale));
    const h = Math.max(2, Math.round(height * scale));
    if (w === this.readTarget.width && h === this.readTarget.height) return;
    this.readTarget.setSize(w, h);
    this.writeTarget.setSize(w, h);
    this.compInputs.uTexel.value.set(1 / w, 1 / h);
    this.reset();
  }

  reset(): void {
    this.resetPending = true;
    this.lastPosition = null;
    this.state.reset();
  }

  private updateMotes(targetHeight: number, playing: boolean): void {
    const t = this.elapsed;
    const alphaScale = playing ? 0.55 : 0.25;
    for (let i = 0; i < MOTE_COUNT; i += 1) {
      const k1 = i / MOTE_COUNT;
      const dist = 1.4 - k1;
      const arg = dist - 0.02 * t;
      // Rising underwater motes from shape_1_per_frame17..22.
      const time2 = t * 0.25 + Math.cos(i);
      const xw = 0.5 + 0.5 * (Math.sin(arg * 14) + 0.02 * Math.cos(arg * 1131));
      const yw = time2 - Math.floor(time2);

      // Convert MilkDrop 0..1 to clip space -1..1 (Y flipped to match warp).
      this.motePositions[i * 3] = xw * 2 - 1;
      this.motePositions[i * 3 + 1] = (1 - yw) * 2 - 1;
      this.motePositions[i * 3 + 2] = 0;

      const rad = 0.01 / dist;
      this.moteSizes[i] = Math.max(2, rad * targetHeight * 1.8);

      this.moteColors[i * 3] = 0.5 + 0.3 * Math.sin(i + arg);
      this.moteColors[i * 3 + 1] = 0.5 + 0.3 * Math.sin(i * 2 + arg);
      this.moteColors[i * 3 + 2] = 0.5 + 0.3 * Math.sin(i - 2 + arg);
      this.moteAlphas[i] = (0.35 + (0.45 * ((i * 7) % 10)) / 10) * alphaScale;
    }
    this.moteGeometry.attributes.position.needsUpdate = true;
    this.moteGeometry.attributes.aSize.needsUpdate = true;
    this.moteGeometry.attributes.aColor.needsUpdate = true;
    this.moteGeometry.attributes.aAlpha.needsUpdate = true;
  }

  update(
    dt: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
    levels: Readonly<AudioLevels>,
  ): void {
    const pos = frame.position;
    if (
      this.lastPosition !== null &&
      (pos < this.lastPosition || pos - this.lastPosition > 0.35)
    ) {
      this.reset();
    }
    this.lastPosition = pos;
    this.elapsed += dt;

    const motion = this.state.update(dt, levels, beat, frame.playing);

    this.warpInputs.uPrevious.value = this.readTarget.texture;
    this.warpInputs.uReset.value = this.resetPending ? 1 : 0;
    this.warpInputs.uScroll.value.set(motion.movX, motion.movY);

    this.updateMotes(this.writeTarget.height, frame.playing);

    const previousTarget = this.renderer.getRenderTarget();
    const previousAutoClear = this.renderer.autoClear;
    this.renderer.setRenderTarget(this.writeTarget);
    try {
      this.renderer.autoClear = true;
      this.renderer.render(this.warpScene, this.camera);
      this.renderer.autoClear = false;
      this.renderer.render(this.moteScene, this.camera);
    } finally {
      this.renderer.autoClear = previousAutoClear;
      this.renderer.setRenderTarget(previousTarget);
    }

    [this.readTarget, this.writeTarget] = [this.writeTarget, this.readTarget];
    this.resetPending = false;

    this.compInputs.uCathedral.value = this.readTarget.texture;
    this.compInputs.uScroll.value.set(motion.movX, motion.movY);
    this.compInputs.uDia.value = motion.dia;
    this.compInputs.uSilhouette.value = motion.silhouette;
    this.compInputs.uWallSweep.value = motion.wallSweep;
    this.compInputs.uRipple.value = motion.ripple;
  }

  dispose(): void {
    this.mesh.removeFromParent();
    this.plane.dispose();
    this.moteGeometry.dispose();
    this.moteMaterial.dispose();
    this.warpMaterial.dispose();
    this.compMaterial.dispose();
    this.readTarget.dispose();
    this.writeTarget.dispose();
  }
}
