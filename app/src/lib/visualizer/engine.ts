import * as THREE from "three";
import type { FractalStyle, VisualizerScene } from "../../store/visualizer";
import { createAttractorScene } from "./attractorScene";
import { createFractalScene, type FractalSceneModule } from "./fractalScene";
import {
  SECTION_PALETTES,
  SPECTRUM_BINS,
  WAVEFORM_SAMPLES,
  type LiveBeatState,
  type ParsedVisualizerFrame,
} from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

const NEBULA_VERTEX = /* glsl */ `
  uniform float uTime;
  uniform float uBass;
  uniform float uBeat;
  uniform float uDownbeat;
  uniform float uFlux;
  uniform sampler2D uSpectrum;

  varying vec3 vNormal;
  varying vec3 vViewPos;
  varying float vEnergy;
  varying float vElev;

  void main() {
    vec3 dir = normalize(position);
    float bandU = clamp(abs(dir.y) * 0.65 + (atan(dir.z, dir.x) / 6.2831853 + 0.5) * 0.35, 0.0, 1.0);
    float spec = texture2D(uSpectrum, vec2(bandU, 0.5)).r;

    float wave = sin(dir.x * 5.0 + uTime * 2.2) * cos(dir.y * 5.0 - uTime * 1.8) * sin(dir.z * 5.0 + uTime * 1.4);
    float disp = spec * 0.95 + wave * (0.14 + uBass * 0.32) + uBeat * 0.18 + uDownbeat * 0.28 + uFlux * 0.22;

    vec3 displaced = position + normal * disp;
    vec4 mvPos = modelViewMatrix * vec4(displaced, 1.0);
    vNormal = normalize(normalMatrix * normal);
    vViewPos = -mvPos.xyz;
    vEnergy = spec;
    vElev = disp;
    gl_Position = projectionMatrix * mvPos;
  }
`;

const NEBULA_FRAGMENT = /* glsl */ `
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;
  uniform float uBeat;
  uniform float uDownbeat;

  varying vec3 vNormal;
  varying vec3 vViewPos;
  varying float vEnergy;
  varying float vElev;

  void main() {
    vec3 n = normalize(vNormal);
    vec3 v = normalize(vViewPos);
    float fresnel = pow(1.0 - max(dot(n, v), 0.0), 2.6);

    vec3 base = mix(uSecondary, uPrimary, clamp(vEnergy * 1.35 + 0.15, 0.0, 1.0));
    vec3 glow = mix(base, uAccent, clamp(fresnel * 0.9 + uDownbeat * 0.45 + vElev * 0.35, 0.0, 1.0));
    float lum = 0.72 + vEnergy * 0.8 + uBeat * 0.25 + fresnel * 0.6;
    gl_FragColor = vec4(glow * lum, 0.96);
  }
`;

const PARTICLE_VERTEX = /* glsl */ `
  attribute float aPhase;
  uniform float uTime;
  uniform float uBass;
  uniform float uDownbeat;
  uniform float uIntensity;

  varying float vAlpha;

  void main() {
    float angle = aPhase + uTime * (0.18 + uIntensity * 0.16);
    float radius = length(position.xz) + uBass * 1.25 + uDownbeat * 1.6;
    vec3 pos = vec3(
      cos(angle) * radius,
      position.y + sin(uTime * 1.5 + aPhase * 3.0) * (0.35 + uBass * 0.5),
      sin(angle) * radius
    );
    vec4 mvPos = modelViewMatrix * vec4(pos, 1.0);
    gl_PointSize = clamp((18.0 + uDownbeat * 14.0 + uBass * 10.0) / -mvPos.z, 1.5, 10.0);
    vAlpha = clamp(0.35 + uBass * 0.45 + uDownbeat * 0.35, 0.25, 1.0);
    gl_Position = projectionMatrix * mvPos;
  }
`;

const PARTICLE_FRAGMENT = /* glsl */ `
  uniform vec3 uAccent;
  varying float vAlpha;

  void main() {
    vec2 c = gl_PointCoord - vec2(0.5);
    float d = length(c);
    if (d > 0.5) discard;
    float soft = smoothstep(0.5, 0.05, d);
    gl_FragColor = vec4(uAccent, soft * vAlpha);
  }
`;

const TERRAIN_ROWS = 64;
const TERRAIN_COLS = 96;
const TUNNEL_RINGS = 28;
const TUNNEL_OUTER_RINGS = 18;
const TUNNEL_RAIL_LANES = 6;
const TUNNEL_RAIL_SEGMENTS = 14;
const TUNNEL_RAIL_COUNT = TUNNEL_RAIL_LANES * TUNNEL_RAIL_SEGMENTS;
const TUNNEL_STAR_COUNT = 900;

/**
 * Hardware-accelerated Three.js WebGL2 visualizer engine (Metal via ANGLE on
 * Apple Silicon) with three switchable 3D scenes driven by real-time NEON FFT
 * frames and `Beat This!` beat/downbeat/structure events.
 */
export class VisualizerEngine {
  private readonly renderer: THREE.WebGLRenderer;
  private readonly scene: THREE.Scene;
  private readonly camera: THREE.PerspectiveCamera;
  private readonly spectrumBytes = new Uint8Array(SPECTRUM_BINS * 4);
  private readonly spectrumTexture: THREE.DataTexture;

  private readonly primaryColor = new THREE.Color(0x22d3ee);
  private readonly secondaryColor = new THREE.Color(0x6366f1);
  private readonly accentColor = new THREE.Color(0xa5f3fc);
  private readonly targetPrimary = new THREE.Color(0x22d3ee);
  private readonly targetSecondary = new THREE.Color(0x6366f1);
  private readonly targetAccent = new THREE.Color(0xa5f3fc);
  private readonly scratchColor = new THREE.Color();
  private readonly dummy = new THREE.Object3D();

  // Scene groups & pluggable scene modules
  private readonly nebulaGroup = new THREE.Group();
  private readonly terrainGroup = new THREE.Group();
  private readonly tunnelGroup = new THREE.Group();
  private readonly sceneCtx: SceneContext;
  private readonly fractalScene: FractalSceneModule;
  private readonly attractorScene: VisualizerSceneModule;

  // Nebula objects
  private readonly nebulaUniforms: Record<string, THREE.IUniform>;
  private readonly particleUniforms: Record<string, THREE.IUniform>;
  private readonly radialBars: THREE.InstancedMesh;
  private readonly shockRing: THREE.Mesh;

  // Terrain objects
  private readonly terrainGeo: THREE.PlaneGeometry;
  private readonly terrainHeights: Float32Array;
  private readonly terrainWireMat: THREE.MeshBasicMaterial;
  private readonly terrainSolidMat: THREE.MeshStandardMaterial;
  private readonly horizonWaveLine: THREE.Line;
  private terrainWriteRow = 0;

  // Tunnel objects
  private readonly tunnelRings: THREE.InstancedMesh;
  private readonly tunnelZ: Float32Array;
  private readonly tunnelOuterRings: THREE.InstancedMesh;
  private readonly tunnelOuterZ: Float32Array;
  private readonly tunnelRails: THREE.InstancedMesh;
  private readonly tunnelRailZ: Float32Array;
  private readonly tunnelStars: THREE.Points;
  private readonly tunnelStarMat: THREE.PointsMaterial;
  private readonly tunnelLight: THREE.PointLight;

  private activeScene: VisualizerScene = "nebula";
  private elapsed = 0;
  private intensity = 0.9;
  private disposed = false;

  constructor(canvas: HTMLCanvasElement, width: number, height: number) {
    this.renderer = new THREE.WebGLRenderer({
      canvas,
      antialias: true,
      alpha: false,
      powerPreference: "high-performance",
    });
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    this.renderer.setSize(Math.max(1, width), Math.max(1, height), false);
    this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
    this.renderer.toneMappingExposure = 1.15;

    this.scene = new THREE.Scene();
    this.scene.background = new THREE.Color(0x06080f);
    this.scene.fog = new THREE.FogExp2(0x06080f, 0.032);

    this.camera = new THREE.PerspectiveCamera(
      58,
      Math.max(1, width) / Math.max(1, height),
      0.1,
      160,
    );
    this.camera.position.set(0, 1.4, 11.5);

    this.spectrumTexture = new THREE.DataTexture(
      this.spectrumBytes,
      SPECTRUM_BINS,
      1,
      THREE.RGBAFormat,
    );
    this.spectrumTexture.magFilter = THREE.LinearFilter;
    this.spectrumTexture.minFilter = THREE.LinearFilter;
    this.spectrumTexture.needsUpdate = true;

    // Shared lighting
    const ambient = new THREE.AmbientLight(0x94a3b8, 0.55);
    const keyLight = new THREE.DirectionalLight(0xffffff, 1.4);
    keyLight.position.set(8, 14, 10);
    this.tunnelLight = new THREE.PointLight(0x38bdf8, 8, 42);
    this.tunnelLight.position.set(0, 0, 4);
    this.scene.add(ambient, keyLight, this.tunnelLight);

    // --- Scene 1: Nebula Core + Radial Spectrum + Orbital Particles ---
    this.nebulaUniforms = {
      uTime: { value: 0 },
      uBass: { value: 0 },
      uBeat: { value: 0 },
      uDownbeat: { value: 0 },
      uFlux: { value: 0 },
      uSpectrum: { value: this.spectrumTexture },
      uPrimary: { value: this.primaryColor },
      uSecondary: { value: this.secondaryColor },
      uAccent: { value: this.accentColor },
    };

    const coreGeo = new THREE.IcosahedronGeometry(2.05, 5);
    const coreMat = new THREE.ShaderMaterial({
      vertexShader: NEBULA_VERTEX,
      fragmentShader: NEBULA_FRAGMENT,
      uniforms: this.nebulaUniforms,
      transparent: true,
    });
    const coreMesh = new THREE.Mesh(coreGeo, coreMat);
    const wireMesh = new THREE.Mesh(
      new THREE.IcosahedronGeometry(2.12, 3),
      new THREE.MeshBasicMaterial({
        color: 0xffffff,
        wireframe: true,
        transparent: true,
        opacity: 0.14,
      }),
    );
    this.nebulaGroup.add(coreMesh, wireMesh);

    const barGeo = new THREE.BoxGeometry(0.11, 1.0, 0.16);
    const barMat = new THREE.MeshStandardMaterial({
      color: 0xffffff,
      roughness: 0.25,
      metalness: 0.65,
      emissive: 0x111827,
    });
    this.radialBars = new THREE.InstancedMesh(barGeo, barMat, SPECTRUM_BINS);
    this.nebulaGroup.add(this.radialBars);

    this.shockRing = new THREE.Mesh(
      new THREE.RingGeometry(2.8, 2.95, 96),
      new THREE.MeshBasicMaterial({
        color: 0xffffff,
        side: THREE.DoubleSide,
        transparent: true,
        opacity: 0.0,
        blending: THREE.AdditiveBlending,
      }),
    );
    this.shockRing.rotation.x = Math.PI * 0.5;
    this.nebulaGroup.add(this.shockRing);

    const particleCount = 1600;
    const pPos = new Float32Array(particleCount * 3);
    const pPhase = new Float32Array(particleCount);
    for (let i = 0; i < particleCount; i += 1) {
      const r = 3.8 + Math.random() * 9.5;
      const theta = Math.random() * Math.PI * 2;
      pPos[i * 3] = Math.cos(theta) * r;
      pPos[i * 3 + 1] = (Math.random() - 0.5) * 6.5;
      pPos[i * 3 + 2] = Math.sin(theta) * r;
      pPhase[i] = theta;
    }
    const particleGeo = new THREE.BufferGeometry();
    particleGeo.setAttribute("position", new THREE.BufferAttribute(pPos, 3));
    particleGeo.setAttribute("aPhase", new THREE.BufferAttribute(pPhase, 1));
    this.particleUniforms = {
      uTime: { value: 0 },
      uBass: { value: 0 },
      uDownbeat: { value: 0 },
      uIntensity: { value: 1.0 },
      uAccent: { value: this.accentColor },
    };
    const particleMat = new THREE.ShaderMaterial({
      vertexShader: PARTICLE_VERTEX,
      fragmentShader: PARTICLE_FRAGMENT,
      uniforms: this.particleUniforms,
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
    });
    this.nebulaGroup.add(new THREE.Points(particleGeo, particleMat));

    // --- Scene 2: 3D Scrolling Frequency Terrain ---
    this.terrainHeights = new Float32Array(TERRAIN_ROWS * TERRAIN_COLS);
    this.terrainGeo = new THREE.PlaneGeometry(
      26,
      36,
      TERRAIN_COLS - 1,
      TERRAIN_ROWS - 1,
    );
    this.terrainGeo.rotateX(-Math.PI / 2);
    const vertCount = TERRAIN_ROWS * TERRAIN_COLS;
    const colors = new Float32Array(vertCount * 3);
    this.terrainGeo.setAttribute("color", new THREE.BufferAttribute(colors, 3));

    this.terrainSolidMat = new THREE.MeshStandardMaterial({
      vertexColors: true,
      roughness: 0.4,
      metalness: 0.55,
      flatShading: true,
    });
    this.terrainWireMat = new THREE.MeshBasicMaterial({
      color: 0x38bdf8,
      wireframe: true,
      transparent: true,
      opacity: 0.28,
    });
    const terrainSolid = new THREE.Mesh(this.terrainGeo, this.terrainSolidMat);
    const terrainWire = new THREE.Mesh(this.terrainGeo, this.terrainWireMat);
    terrainWire.position.y = 0.03;
    this.terrainGroup.add(terrainSolid, terrainWire);

    const horizonGeo = new THREE.BufferGeometry();
    horizonGeo.setAttribute(
      "position",
      new THREE.BufferAttribute(new Float32Array(WAVEFORM_SAMPLES * 3), 3),
    );
    this.horizonWaveLine = new THREE.Line(
      horizonGeo,
      new THREE.LineBasicMaterial({ color: 0xffffff }),
    );
    this.horizonWaveLine.position.set(0, 4.8, -16);
    this.terrainGroup.add(this.horizonWaveLine);

    // --- Scene 3: Beat-Locked Hyper-Tunnel + Architectural Outer Corridor ---
    const ringGeo = new THREE.TorusGeometry(4.2, 0.075, 10, 6);
    const ringMat = new THREE.MeshStandardMaterial({
      color: 0xffffff,
      roughness: 0.2,
      metalness: 0.7,
      emissive: 0x1e293b,
    });
    this.tunnelRings = new THREE.InstancedMesh(ringGeo, ringMat, TUNNEL_RINGS);
    this.tunnelZ = new Float32Array(TUNNEL_RINGS);
    for (let i = 0; i < TUNNEL_RINGS; i += 1) {
      this.tunnelZ[i] = -i * 2.2;
    }
    this.tunnelGroup.add(this.tunnelRings);

    // Supporting layer 1: larger, counter-rotating outer architectural halo rings
    const outerRingGeo = new THREE.TorusGeometry(7.4, 0.045, 8, 12);
    const outerRingMat = new THREE.MeshBasicMaterial({
      color: 0xffffff,
      transparent: true,
      opacity: 0.38,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    });
    this.tunnelOuterRings = new THREE.InstancedMesh(
      outerRingGeo,
      outerRingMat,
      TUNNEL_OUTER_RINGS,
    );
    this.tunnelOuterZ = new Float32Array(TUNNEL_OUTER_RINGS);
    for (let i = 0; i < TUNNEL_OUTER_RINGS; i += 1) {
      this.tunnelOuterZ[i] = -i * 3.6;
    }
    this.tunnelGroup.add(this.tunnelOuterRings);

    // Supporting layer 2: 6 longitudinal glowing equalizer guide rails framing the corridor
    const railGeo = new THREE.BoxGeometry(0.08, 0.08, 2.1);
    const railMat = new THREE.MeshBasicMaterial({
      color: 0xffffff,
      transparent: true,
      opacity: 0.72,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    });
    this.tunnelRails = new THREE.InstancedMesh(
      railGeo,
      railMat,
      TUNNEL_RAIL_COUNT,
    );
    this.tunnelRailZ = new Float32Array(TUNNEL_RAIL_SEGMENTS);
    for (let s = 0; s < TUNNEL_RAIL_SEGMENTS; s += 1) {
      this.tunnelRailZ[s] = -s * 4.4;
    }
    this.tunnelGroup.add(this.tunnelRails);

    // Supporting layer 3: hollow-cylinder warp starfield streaming outside the rings
    const starPos = new Float32Array(TUNNEL_STAR_COUNT * 3);
    for (let i = 0; i < TUNNEL_STAR_COUNT; i += 1) {
      const angle = Math.random() * Math.PI * 2;
      const radius = 5.4 + Math.random() * 8.5;
      starPos[i * 3] = Math.cos(angle) * radius;
      starPos[i * 3 + 1] = Math.sin(angle) * radius;
      starPos[i * 3 + 2] = 10 - Math.random() * 72;
    }
    const starGeo = new THREE.BufferGeometry();
    starGeo.setAttribute("position", new THREE.BufferAttribute(starPos, 3));
    this.tunnelStarMat = new THREE.PointsMaterial({
      color: 0xa5f3fc,
      size: 0.14,
      transparent: true,
      opacity: 0.75,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    });
    this.tunnelStars = new THREE.Points(starGeo, this.tunnelStarMat);
    this.tunnelGroup.add(this.tunnelStars);

    this.sceneCtx = {
      scene: this.scene,
      camera: this.camera,
      spectrumTexture: this.spectrumTexture,
      primaryColor: this.primaryColor,
      secondaryColor: this.secondaryColor,
      accentColor: this.accentColor,
    };
    this.fractalScene = createFractalScene(this.sceneCtx);
    this.fractalScene.resize?.(Math.max(1, width), Math.max(1, height));
    this.attractorScene = createAttractorScene(this.sceneCtx);

    this.scene.add(
      this.nebulaGroup,
      this.terrainGroup,
      this.tunnelGroup,
      this.fractalScene.group,
      this.attractorScene.group,
    );
    this.setScene("nebula");
  }

  setScene(scene: VisualizerScene): void {
    this.activeScene = scene;
    this.nebulaGroup.visible = scene === "nebula";
    this.terrainGroup.visible = scene === "terrain";
    this.tunnelGroup.visible = scene === "tunnel";
    this.fractalScene.group.visible = scene === "fractal";
    this.attractorScene.group.visible = scene === "attractor";
    if (scene !== "attractor") {
      this.camera.up.set(0, 1, 0);
      if (Math.abs(this.camera.fov - 58) > 0.01) {
        this.camera.fov = 58;
        this.camera.updateProjectionMatrix();
      }
    }
  }

  setFractalStyle(style: FractalStyle): void {
    this.fractalScene.setStyle(style);
  }

  resize(width: number, height: number): void {
    if (this.disposed || width <= 0 || height <= 0) return;
    this.camera.aspect = width / height;
    this.camera.updateProjectionMatrix();
    this.renderer.setSize(width, height, false);
    this.fractalScene.resize?.(width, height);
    this.attractorScene.resize?.(width, height);
  }

  renderFrame(
    dtSec: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
  ): void {
    if (this.disposed) return;
    const dt = Math.min(0.05, Math.max(0.001, dtSec));
    this.elapsed += dt;

    // Smoothly morph palette to match the current structural section.
    const palette = beat.section
      ? SECTION_PALETTES[beat.section.kind]
      : SECTION_PALETTES.verse;
    this.targetPrimary.setHex(palette.primary);
    this.targetSecondary.setHex(palette.secondary);
    this.targetAccent.setHex(palette.accent);
    const lerpRate = Math.min(1, dt * 2.4);
    this.primaryColor.lerp(this.targetPrimary, lerpRate);
    this.secondaryColor.lerp(this.targetSecondary, lerpRate);
    this.accentColor.lerp(this.targetAccent, lerpRate);
    this.intensity += (palette.intensity - this.intensity) * lerpRate;

    // Upload 128-bin NEON FFT into GPU texture.
    for (let i = 0; i < SPECTRUM_BINS; i += 1) {
      const v = Math.min(255, Math.max(0, Math.round(frame.spectrum[i] * 255)));
      const o = i * 4;
      this.spectrumBytes[o] = v;
      this.spectrumBytes[o + 1] = v;
      this.spectrumBytes[o + 2] = v;
      this.spectrumBytes[o + 3] = 255;
    }
    this.spectrumTexture.needsUpdate = true;

    this.tunnelLight.color.copy(this.primaryColor);
    this.tunnelLight.intensity =
      6 + frame.subBass * 10 + beat.downbeatPulse * 14;

    if (this.activeScene === "nebula") {
      this.updateNebula(frame, beat);
    } else if (this.activeScene === "terrain") {
      this.updateTerrain(frame, beat);
    } else if (this.activeScene === "tunnel") {
      this.updateTunnel(dt, frame, beat);
    } else if (this.activeScene === "fractal") {
      this.fractalScene.update(
        dt,
        this.elapsed,
        this.intensity,
        frame,
        beat,
        this.sceneCtx,
      );
    } else {
      this.attractorScene.update(
        dt,
        this.elapsed,
        this.intensity,
        frame,
        beat,
        this.sceneCtx,
      );
    }

    this.renderer.render(this.scene, this.camera);
  }

  private updateNebula(
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
  ): void {
    this.nebulaUniforms.uTime.value = this.elapsed;
    this.nebulaUniforms.uBass.value = frame.subBass * this.intensity;
    this.nebulaUniforms.uBeat.value = beat.beatPulse;
    this.nebulaUniforms.uDownbeat.value = beat.downbeatPulse;
    this.nebulaUniforms.uFlux.value = frame.onsetFlux;

    this.particleUniforms.uTime.value = this.elapsed;
    this.particleUniforms.uBass.value = frame.subBass;
    this.particleUniforms.uDownbeat.value = beat.downbeatPulse;
    this.particleUniforms.uIntensity.value = this.intensity;

    // Update 128 instanced radial spectrum bars in one draw call.
    const radius = 4.0 + frame.subBass * 0.45 + beat.beatPulse * 0.25;
    for (let i = 0; i < SPECTRUM_BINS; i += 1) {
      const angle = (i / SPECTRUM_BINS) * Math.PI * 2 + this.elapsed * 0.14;
      const amp = frame.spectrum[i] * this.intensity;
      const height = 0.22 + amp * 3.4;
      this.dummy.position.set(
        Math.cos(angle) * radius,
        Math.sin(angle) * radius,
        Math.sin(angle * 3 + this.elapsed) * 0.25,
      );
      this.dummy.rotation.set(0, 0, angle - Math.PI / 2);
      this.dummy.scale.set(1, height, 1 + amp * 0.8);
      this.dummy.updateMatrix();
      this.radialBars.setMatrixAt(i, this.dummy.matrix);

      this.scratchColor
        .copy(this.secondaryColor)
        .lerp(this.primaryColor, Math.min(1, amp * 1.15))
        .lerp(this.accentColor, beat.downbeatPulse * 0.55);
      this.radialBars.setColorAt(i, this.scratchColor);
    }
    this.radialBars.instanceMatrix.needsUpdate = true;
    if (this.radialBars.instanceColor) {
      this.radialBars.instanceColor.needsUpdate = true;
    }

    // Downbeat shockwave ring
    const ringMat = this.shockRing.material as THREE.MeshBasicMaterial;
    ringMat.color.copy(this.accentColor);
    ringMat.opacity = beat.downbeatPulse * 0.85;
    const shockScale = 1.0 + (1.0 - beat.downbeatPulse) * 2.8;
    this.shockRing.scale.set(shockScale, shockScale, 1);

    // Subtle beat-locked camera orbit
    const camR = 11.4 - frame.subBass * 0.9 - beat.downbeatPulse * 0.8;
    this.camera.position.set(
      Math.sin(this.elapsed * 0.24) * 3.2,
      1.3 + Math.cos(this.elapsed * 0.19) * 1.1,
      camR,
    );
    this.camera.lookAt(0, 0, 0);
  }

  private updateTerrain(
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
  ): void {
    // Write newest spectrum row into scrolling ring buffer.
    const row = this.terrainWriteRow;
    for (let c = 0; c < TERRAIN_COLS; c += 1) {
      const bin = Math.min(
        SPECTRUM_BINS - 1,
        Math.floor((c / TERRAIN_COLS) * SPECTRUM_BINS),
      );
      const edgeFade = Math.sin((c / (TERRAIN_COLS - 1)) * Math.PI);
      const h =
        frame.spectrum[bin] *
        (3.4 + beat.beatPulse * 1.1 + beat.downbeatPulse * 1.2) *
        this.intensity *
        (0.25 + 0.75 * edgeFade);
      this.terrainHeights[row * TERRAIN_COLS + c] = h;
    }
    this.terrainWriteRow = (this.terrainWriteRow + 1) % TERRAIN_ROWS;

    const posAttr = this.terrainGeo.getAttribute(
      "position",
    ) as THREE.BufferAttribute;
    const colAttr = this.terrainGeo.getAttribute(
      "color",
    ) as THREE.BufferAttribute;

    for (let r = 0; r < TERRAIN_ROWS; r += 1) {
      const srcRow = (this.terrainWriteRow + r) % TERRAIN_ROWS;
      const depthFade = r / (TERRAIN_ROWS - 1);
      for (let c = 0; c < TERRAIN_COLS; c += 1) {
        const idx = r * TERRAIN_COLS + c;
        const h = this.terrainHeights[srcRow * TERRAIN_COLS + c];
        posAttr.setY(idx, h);

        const t = Math.min(1, h / 3.8);
        this.scratchColor
          .copy(this.secondaryColor)
          .lerp(this.primaryColor, t)
          .lerp(this.accentColor, Math.max(0, t - 0.6) * 1.6)
          .multiplyScalar(0.35 + 0.65 * depthFade);
        colAttr.setXYZ(
          idx,
          this.scratchColor.r,
          this.scratchColor.g,
          this.scratchColor.b,
        );
      }
    }
    posAttr.needsUpdate = true;
    colAttr.needsUpdate = true;
    this.terrainGeo.computeVertexNormals();
    this.terrainWireMat.color.copy(this.accentColor);
    this.terrainWireMat.opacity = 0.2 + beat.beatPulse * 0.25;

    // Update horizon waveform ribbon
    const wPos = this.horizonWaveLine.geometry.getAttribute(
      "position",
    ) as THREE.BufferAttribute;
    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      const x = (i / (WAVEFORM_SAMPLES - 1) - 0.5) * 26;
      const y = frame.waveform[i] * 3.2;
      wPos.setXYZ(i, x, y, 0);
    }
    wPos.needsUpdate = true;
    (this.horizonWaveLine.material as THREE.LineBasicMaterial).color.copy(
      this.accentColor,
    );

    this.camera.position.set(
      Math.sin(this.elapsed * 0.22) * 3.8,
      5.2 + frame.subBass * 0.8 + beat.downbeatPulse * 0.6,
      16.5,
    );
    this.camera.lookAt(0, 1.4, -6);
  }

  private updateTunnel(
    dt: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
  ): void {
    const speed =
      (frame.playing ? 8.5 : 1.5) * this.intensity +
      frame.subBass * 9.0 +
      beat.downbeatPulse * 12.0;

    for (let i = 0; i < TUNNEL_RINGS; i += 1) {
      this.tunnelZ[i] += dt * speed;
      if (this.tunnelZ[i] > 10) {
        this.tunnelZ[i] -= TUNNEL_RINGS * 2.2;
      }
      const z = this.tunnelZ[i];
      const bin = Math.min(
        SPECTRUM_BINS - 1,
        Math.floor((i / TUNNEL_RINGS) * (SPECTRUM_BINS * 0.65)),
      );
      const spec = frame.spectrum[bin];
      const scale = 0.85 + spec * 0.65 + beat.beatPulse * 0.18;
      this.dummy.position.set(
        Math.sin(z * 0.08 + this.elapsed) * 0.65,
        Math.cos(z * 0.08 + this.elapsed * 0.8) * 0.65,
        z,
      );
      this.dummy.rotation.set(
        0,
        0,
        this.elapsed * 0.35 + i * 0.18 + beat.downbeatPulse * 0.25,
      );
      this.dummy.scale.set(scale, scale, 1 + spec * 1.4);
      this.dummy.updateMatrix();
      this.tunnelRings.setMatrixAt(i, this.dummy.matrix);

      this.scratchColor
        .copy(this.secondaryColor)
        .lerp(this.primaryColor, spec)
        .lerp(this.accentColor, beat.downbeatPulse * 0.65);
      this.tunnelRings.setColorAt(i, this.scratchColor);
    }
    this.tunnelRings.instanceMatrix.needsUpdate = true;
    if (this.tunnelRings.instanceColor) {
      this.tunnelRings.instanceColor.needsUpdate = true;
    }

    // Supporting layer 1: counter-rotating outer architectural halo rings
    const outerSpan = TUNNEL_OUTER_RINGS * 3.6;
    for (let i = 0; i < TUNNEL_OUTER_RINGS; i += 1) {
      this.tunnelOuterZ[i] += dt * speed * 0.55;
      if (this.tunnelOuterZ[i] > 10) {
        this.tunnelOuterZ[i] -= outerSpan;
      }
      const z = this.tunnelOuterZ[i];
      const bin = Math.min(
        SPECTRUM_BINS - 1,
        Math.floor((i / TUNNEL_OUTER_RINGS) * (SPECTRUM_BINS * 0.8)),
      );
      const spec = frame.spectrum[bin];
      const scale = 0.96 + spec * 0.28 + beat.downbeatPulse * 0.14;
      this.dummy.position.set(
        Math.sin(z * 0.06 + this.elapsed * 0.7) * 0.45,
        Math.cos(z * 0.06 + this.elapsed * 0.6) * 0.45,
        z,
      );
      this.dummy.rotation.set(0, 0, -this.elapsed * 0.22 - i * 0.14);
      this.dummy.scale.set(scale, scale, 1);
      this.dummy.updateMatrix();
      this.tunnelOuterRings.setMatrixAt(i, this.dummy.matrix);

      this.scratchColor
        .copy(this.secondaryColor)
        .lerp(this.accentColor, 0.25 + spec * 0.55 + beat.downbeatPulse * 0.2);
      this.tunnelOuterRings.setColorAt(i, this.scratchColor);
    }
    this.tunnelOuterRings.instanceMatrix.needsUpdate = true;
    if (this.tunnelOuterRings.instanceColor) {
      this.tunnelOuterRings.instanceColor.needsUpdate = true;
    }

    // Supporting layer 2: 6 longitudinal equalizer guide rails along the corridor walls
    const railSpan = TUNNEL_RAIL_SEGMENTS * 4.4;
    for (let s = 0; s < TUNNEL_RAIL_SEGMENTS; s += 1) {
      this.tunnelRailZ[s] += dt * speed * 0.92;
      if (this.tunnelRailZ[s] > 10) {
        this.tunnelRailZ[s] -= railSpan;
      }
      const z = this.tunnelRailZ[s];
      const cx = Math.sin(z * 0.08 + this.elapsed) * 0.65;
      const cy = Math.cos(z * 0.08 + this.elapsed * 0.8) * 0.65;
      const bin = Math.min(
        SPECTRUM_BINS - 1,
        Math.floor((s / TUNNEL_RAIL_SEGMENTS) * (SPECTRUM_BINS * 0.75)),
      );
      const spec = frame.spectrum[bin];

      for (let lane = 0; lane < TUNNEL_RAIL_LANES; lane += 1) {
        const idx = s * TUNNEL_RAIL_LANES + lane;
        const angle =
          (lane / TUNNEL_RAIL_LANES) * Math.PI * 2 + this.elapsed * 0.18;
        const radius = 5.65 + spec * 0.55 + beat.beatPulse * 0.2;
        this.dummy.position.set(
          cx + Math.cos(angle) * radius,
          cy + Math.sin(angle) * radius,
          z,
        );
        this.dummy.rotation.set(0, 0, angle);
        this.dummy.scale.set(
          0.7 + spec * 1.4,
          0.7 + spec * 1.4,
          0.65 + spec * 1.15 + beat.beatPulse * 0.35,
        );
        this.dummy.updateMatrix();
        this.tunnelRails.setMatrixAt(idx, this.dummy.matrix);

        this.scratchColor
          .copy(this.primaryColor)
          .lerp(this.accentColor, spec * 0.6 + beat.downbeatPulse * 0.4);
        this.tunnelRails.setColorAt(idx, this.scratchColor);
      }
    }
    this.tunnelRails.instanceMatrix.needsUpdate = true;
    if (this.tunnelRails.instanceColor) {
      this.tunnelRails.instanceColor.needsUpdate = true;
    }

    // Supporting layer 3: warp starfield streaming outside the central corridor
    const starPos = this.tunnelStars.geometry.getAttribute(
      "position",
    ) as THREE.BufferAttribute;
    const starStep = dt * speed * 1.45;
    for (let i = 0; i < TUNNEL_STAR_COUNT; i += 1) {
      let z = starPos.getZ(i) + starStep;
      if (z > 10) z -= 72;
      starPos.setZ(i, z);
    }
    starPos.needsUpdate = true;
    this.tunnelStarMat.color
      .copy(this.primaryColor)
      .lerp(this.accentColor, 0.45 + beat.downbeatPulse * 0.5);
    this.tunnelStarMat.opacity =
      0.45 + frame.highs * 0.35 + beat.beatPulse * 0.2;

    this.camera.position.set(
      Math.sin(this.elapsed * 0.6) * 0.5,
      Math.cos(this.elapsed * 0.5) * 0.4,
      11.5 - beat.beatPulse * 0.45,
    );
    this.camera.lookAt(0, 0, -24);
  }

  dispose(): void {
    this.disposed = true;
    this.fractalScene.dispose();
    this.attractorScene.dispose();
    this.spectrumTexture.dispose();
    this.scene.traverse((obj) => {
      if (
        obj instanceof THREE.Mesh ||
        obj instanceof THREE.Points ||
        obj instanceof THREE.Line
      ) {
        obj.geometry.dispose();
        const mats = Array.isArray(obj.material)
          ? obj.material
          : [obj.material];
        for (const m of mats) m.dispose();
      }
    });
    this.renderer.dispose();
  }
}
