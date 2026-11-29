import * as THREE from "three";
import type { FractalStyle, VisualizerScene } from "../../store/visualizer";
import { blackHoleFragment, pulsarFragment } from "./astronomyShaders";
import { createAttractorScene } from "./attractorScene";
import {
  attractorBackdropFragment,
  coreFragment,
  screenVertex,
  terrainFragment,
  terrainSkyFragment,
  terrainVertex,
  tunnelFragment,
} from "./cinematicShaders";
import { createFractalScene } from "./fractalScene";
import {
  SECTION_PALETTES,
  SPECTRUM_BINS,
  type LiveBeatState,
  type ParsedVisualizerFrame,
} from "./frame";
import {
  PULSAR_WAVE_ROWS,
  PULSAR_WAVE_WIDTH,
  PulsarWaves,
} from "./pulsarWaves";
import type { SceneContext } from "./scene";
import { SceneVariations, TunnelImpact } from "./sceneMotion";

const HISTORY_ROWS = 96;
const TERRAIN_LENGTH = 43;
const HISTORY_STEP = 1 / 30;

function damp(current: number, target: number, dt: number): number {
  const timeConstant = target > current ? 0.032 : 0.14;
  return THREE.MathUtils.damp(current, target, 1 / timeConstant, dt);
}

function signalTexture(
  bytes: Uint8Array,
  width: number,
  rows: number,
): THREE.DataTexture {
  const texture = new THREE.DataTexture(bytes, width, rows, THREE.RedFormat);
  texture.magFilter = THREE.LinearFilter;
  texture.minFilter = THREE.LinearFilter;
  texture.needsUpdate = true;
  return texture;
}

function screen(
  fragmentShader: string,
  uniforms: Record<string, THREE.IUniform>,
) {
  const mesh = new THREE.Mesh(
    new THREE.PlaneGeometry(2, 2),
    new THREE.ShaderMaterial({
      vertexShader: screenVertex,
      fragmentShader,
      uniforms,
      depthTest: false,
      depthWrite: false,
      toneMapped: false,
    }),
  );
  mesh.frustumCulled = false;
  mesh.renderOrder = -1;
  return mesh;
}

export class VisualizerEngine {
  private readonly renderer: THREE.WebGLRenderer;
  private readonly scene = new THREE.Scene();
  private readonly camera = new THREE.PerspectiveCamera(58, 1, 0.1, 160);
  private readonly spectrumBytes = new Uint8Array(SPECTRUM_BINS);
  private readonly smoothedSpectrum = new Float32Array(SPECTRUM_BINS);
  private readonly spectrumTexture = signalTexture(
    this.spectrumBytes,
    SPECTRUM_BINS,
    1,
  );
  private readonly historyBytes = new Uint8Array(SPECTRUM_BINS * HISTORY_ROWS);
  private readonly historyTexture = signalTexture(
    this.historyBytes,
    SPECTRUM_BINS,
    HISTORY_ROWS,
  );
  private historyHead = -1;
  private historyTime = 0;
  private lastTerrainPosition: number | null = null;

  private readonly primaryColor = new THREE.Color(0x22d3ee);
  private readonly secondaryColor = new THREE.Color(0x6366f1);
  private readonly accentColor = new THREE.Color(0xa5f3fc);
  private readonly targetColor = new THREE.Color();
  private readonly uniforms = {
    uResolution: { value: new THREE.Vector2() },
    uTime: { value: 0 },
    uVariants: { value: new THREE.Vector3(1, 0, 0) },
    uKickAge: { value: 1 },
    uKickStrength: { value: 0 },
    uTravel: { value: 0 },
    uBass: { value: 0 },
    uMids: { value: 0 },
    uHighs: { value: 0 },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uSpectrum: { value: this.spectrumTexture },
    uPrimary: { value: this.primaryColor },
    uSecondary: { value: this.secondaryColor },
    uAccent: { value: this.accentColor },
  };
  private readonly terrainUniforms = {
    ...this.uniforms,
    uHistory: { value: this.historyTexture },
    uHead: { value: 0 },
    uScroll: { value: 0 },
    uRows: { value: HISTORY_ROWS },
    uBins: { value: SPECTRUM_BINS },
    uLength: { value: TERRAIN_LENGTH },
  };
  private readonly pulsarWaves = new PulsarWaves();
  private readonly pulsarTexture = signalTexture(
    this.pulsarWaves.bytes,
    PULSAR_WAVE_WIDTH,
    PULSAR_WAVE_ROWS,
  );
  private readonly pulsarUniforms = {
    ...this.uniforms,
    uWaves: { value: this.pulsarTexture },
    uWaveHead: { value: 0 },
    uWavePhase: { value: 0 },
  };
  private readonly sceneCtx: SceneContext = {
    scene: this.scene,
    camera: this.camera,
    spectrumTexture: this.spectrumTexture,
    primaryColor: this.primaryColor,
    secondaryColor: this.secondaryColor,
    accentColor: this.accentColor,
  };

  private readonly fractal = createFractalScene(this.sceneCtx);
  private readonly attractor = createAttractorScene(this.sceneCtx);
  private readonly terrain = new THREE.Group();
  private readonly scenes: Record<VisualizerScene, THREE.Object3D> = {
    nebula: screen(coreFragment, this.uniforms),
    terrain: this.terrain,
    tunnel: screen(tunnelFragment, this.uniforms),
    fractal: this.fractal.group,
    attractor: new THREE.Group(),
    blackHole: screen(blackHoleFragment, this.uniforms),
    pulsar: screen(pulsarFragment, this.pulsarUniforms),
  };

  private readonly variations = {
    nebula: new SceneVariations(),
    terrain: new SceneVariations(),
    tunnel: new SceneVariations(),
    pulsar: new SceneVariations(),
  };
  private readonly tunnelImpact = new TunnelImpact();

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
    this.scene.background = new THREE.Color(0x06080f);
    // Smooth interpolation can sample across the circular history seam.
    this.historyTexture.wrapT = THREE.RepeatWrapping;

    const terrainGeometry = new THREE.PlaneGeometry(
      30,
      TERRAIN_LENGTH,
      191,
      255,
    );
    const terrainSurface = new THREE.Mesh(
      terrainGeometry,
      new THREE.ShaderMaterial({
        vertexShader: terrainVertex,
        fragmentShader: terrainFragment,
        uniforms: this.terrainUniforms,
        toneMapped: false,
      }),
    );
    terrainSurface.rotation.x = -Math.PI / 2;
    terrainSurface.position.z = -2.5;
    terrainSurface.frustumCulled = false;
    this.terrain.add(screen(terrainSkyFragment, this.uniforms), terrainSurface);
    this.scenes.attractor.add(
      screen(attractorBackdropFragment, this.uniforms),
      this.attractor.group,
    );

    this.scene.add(...Object.values(this.scenes));
    this.setScene("nebula");
    this.resize(Math.max(1, width), Math.max(1, height));
  }

  setScene(scene: VisualizerScene): void {
    if (scene === "pulsar" && this.activeScene !== scene) {
      this.pulsarWaves.reset();
    }
    this.activeScene = scene;
    for (const [id, group] of Object.entries(this.scenes)) {
      group.visible = scene === id;
    }
    if (scene !== "attractor") {
      this.camera.up.set(0, 1, 0);
      this.camera.fov = 58;
      this.camera.updateProjectionMatrix();
    }
  }

  setFractalStyle(style: FractalStyle): void {
    this.fractal.setStyle(style);
  }

  resize(width: number, height: number): void {
    if (this.disposed || width <= 0 || height <= 0) return;
    this.camera.aspect = width / height;
    this.camera.updateProjectionMatrix();
    this.renderer.setSize(width, height, false);
    const resolution = this.renderer.getDrawingBufferSize(
      this.uniforms.uResolution.value,
    );
    this.fractal.resize?.(resolution.x, resolution.y);
    this.attractor.resize?.(width, height);
  }

  renderFrame(
    dtSec: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
  ): void {
    if (this.disposed) return;
    const dt = Math.min(0.05, Math.max(0.001, dtSec));
    this.elapsed += dt;

    const palette = SECTION_PALETTES[beat.section?.kind ?? "verse"];
    const blend = 1 - Math.exp(-dt * 2.4);
    this.primaryColor.lerp(this.targetColor.setHex(palette.primary), blend);
    this.secondaryColor.lerp(this.targetColor.setHex(palette.secondary), blend);
    this.accentColor.lerp(this.targetColor.setHex(palette.accent), blend);
    this.intensity += (palette.intensity - this.intensity) * blend;

    for (let bin = 0; bin < SPECTRUM_BINS; bin += 1) {
      const target = frame.playing ? frame.spectrum[bin] : 0;
      const value = damp(this.smoothedSpectrum[bin], target, dt);
      this.smoothedSpectrum[bin] = value;
      this.spectrumBytes[bin] = Math.round(
        THREE.MathUtils.clamp(value, 0, 1) * 255,
      );
    }
    this.spectrumTexture.needsUpdate = true;

    const uniforms = this.uniforms;
    uniforms.uTime.value = this.elapsed;
    uniforms.uBass.value = damp(
      uniforms.uBass.value,
      frame.playing
        ? (frame.subBass * 0.75 + frame.bass * 0.25) * this.intensity
        : 0,
      dt,
    );
    uniforms.uMids.value = damp(
      uniforms.uMids.value,
      frame.playing ? frame.mids : 0,
      dt,
    );
    uniforms.uHighs.value = damp(
      uniforms.uHighs.value,
      frame.playing ? frame.highs : 0,
      dt,
    );
    uniforms.uBeat.value = damp(
      uniforms.uBeat.value,
      frame.playing ? beat.beatPulse : 0,
      dt,
    );
    uniforms.uDownbeat.value = damp(
      uniforms.uDownbeat.value,
      frame.playing ? beat.downbeatPulse : 0,
      dt,
    );

    const { activeScene } = this;
    if (
      activeScene === "nebula" ||
      activeScene === "terrain" ||
      activeScene === "tunnel" ||
      activeScene === "pulsar"
    ) {
      const variations = this.variations[activeScene];
      variations.update(dt, frame.playing, beat);
      uniforms.uVariants.value.setScalar(0);
      uniforms.uVariants.value.setComponent(
        variations.current,
        1 - variations.blend,
      );
      if (variations.next !== variations.current) {
        uniforms.uVariants.value.setComponent(
          variations.next,
          variations.blend,
        );
      }
    }

    switch (activeScene) {
      case "terrain":
        this.updateTerrain(dt, frame.position);
        break;
      case "tunnel":
        this.tunnelImpact.update(dt, frame, beat.beatPulse);
        uniforms.uKickAge.value = this.tunnelImpact.age;
        uniforms.uKickStrength.value = this.tunnelImpact.strength;
        uniforms.uTravel.value +=
          dt *
          ((frame.playing ? 2.0 : 0.3) +
            uniforms.uBass.value * 1.5 +
            this.tunnelImpact.strength *
              Math.exp(-this.tunnelImpact.age * 18) *
              3.0);
        break;
      case "pulsar":
        if (this.pulsarWaves.update(dt, frame)) {
          this.pulsarTexture.needsUpdate = true;
        }
        this.pulsarUniforms.uWaveHead.value = this.pulsarWaves.head;
        this.pulsarUniforms.uWavePhase.value = this.pulsarWaves.phase;
        break;
      case "fractal":
        this.fractal.update(
          dt,
          this.elapsed,
          this.intensity,
          frame,
          beat,
          this.sceneCtx,
        );
        break;
      case "attractor":
        this.attractor.update(
          dt,
          this.elapsed,
          this.intensity,
          frame,
          beat,
          this.sceneCtx,
        );
        break;
    }

    this.renderer.render(this.scene, this.camera);
  }

  private updateTerrain(dt: number, position: number): void {
    if (
      this.lastTerrainPosition !== null &&
      (position < this.lastTerrainPosition ||
        position - this.lastTerrainPosition > 0.35)
    ) {
      this.historyBytes.fill(0);
      this.historyHead = -1;
      this.historyTime = 0;
    }
    this.lastTerrainPosition = position;

    // Record time, not render frames, so history spans the same 3.2 seconds
    // on a standard display and a 120 Hz display.
    this.historyTime += dt;
    while (this.historyTime >= HISTORY_STEP || this.historyHead === -1) {
      this.historyTime = Math.max(0, this.historyTime - HISTORY_STEP);
      this.historyHead = (this.historyHead + 1) % HISTORY_ROWS;
      this.historyBytes.set(
        this.spectrumBytes,
        this.historyHead * SPECTRUM_BINS,
      );
      this.historyTexture.needsUpdate = true;
    }
    this.terrainUniforms.uHead.value = this.historyHead;
    this.terrainUniforms.uScroll.value = this.historyTime / HISTORY_STEP;

    this.camera.position.set(Math.sin(this.elapsed * 0.16) * 2.0, 6.4, 17);
    this.camera.lookAt(0, 1.15, -7.0);
  }

  dispose(): void {
    this.disposed = true;
    this.fractal.dispose();
    this.attractor.dispose();
    this.fractal.group.removeFromParent();
    this.attractor.group.removeFromParent();
    this.spectrumTexture.dispose();
    this.historyTexture.dispose();
    this.pulsarTexture.dispose();
    this.scene.traverse((object) => {
      if (object instanceof THREE.Mesh) {
        object.geometry.dispose();
        const materials = Array.isArray(object.material)
          ? object.material
          : [object.material];
        for (const material of materials) material.dispose();
      }
    });
    this.renderer.dispose();
  }
}
