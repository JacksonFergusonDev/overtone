import * as THREE from "three";
import type {
  VisualizerScene,
  VisualizerSelection,
} from "../../store/visualizer";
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
import { FeedbackScene } from "./feedbackScene";
import { AudioLevelTracker, type LoudnessReference } from "./loudness";
import { createLatticeScene } from "./latticeScene";
import { createParticleScene } from "./particleScene";
import {
  createKishimisuFractalScene,
  KISHIMISU_LOOKS,
} from "./kishimisuFractal";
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
import {
  mosaicFragment,
  pixelFragment,
  synthwaveFragment,
} from "./retroShaders";
import { ResolutionGovernor } from "./resolution";
import type { SceneContext } from "./scene";
import {
  BarCadence,
  SceneShuffle,
  SceneVariations,
  BassImpact,
  type SceneBars,
  type SceneClock,
} from "./sceneMotion";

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
  private readonly feedback: FeedbackScene;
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
  /** Rows written since the last reset; older rows mirror the newest one. */
  private historyFilled = 0;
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
    uDiskSpin: { value: 0 },
    uKick: { value: 0 },
    uHiHat: { value: 0 },
    uBrightness: { value: 0 },
    uOnset: { value: 0 },
    uSubBass: { value: 0 },
    uDrive: { value: 0 },
    uTravel: { value: 0 },
    uBass: { value: 0 },
    uMids: { value: 0 },
    uHighs: { value: 0 },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uLoudness: { value: 0 },
    uBassLevel: { value: 0 },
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
    uWaveRadii: { value: this.pulsarWaves.radii },
  };
  private readonly levels = new AudioLevelTracker();
  private readonly sceneCtx: SceneContext = {
    scene: this.scene,
    camera: this.camera,
    spectrumTexture: this.spectrumTexture,
    primaryColor: this.primaryColor,
    secondaryColor: this.secondaryColor,
    accentColor: this.accentColor,
    levels: this.levels,
    audioUniforms: this.uniforms,
    variants: this.uniforms.uVariants.value,
  };

  private readonly fractal = createKishimisuFractalScene(this.sceneCtx);
  private readonly attractor = createAttractorScene(this.sceneCtx);
  private readonly terrain = new THREE.Group();
  private readonly particles: ReturnType<typeof createParticleScene>;
  private readonly lattice = createLatticeScene(this.sceneCtx);
  private readonly scenes: Record<VisualizerScene, THREE.Object3D> = {
    nebula: screen(coreFragment, this.uniforms),
    terrain: this.terrain,
    tunnel: screen(tunnelFragment, this.uniforms),
    fractal: this.fractal.group,
    attractor: new THREE.Group(),
    blackHole: screen(blackHoleFragment, this.uniforms),
    pulsar: screen(pulsarFragment, this.pulsarUniforms),
    ink: new THREE.Group(),
    afterimage: new THREE.Group(),
    synthwave: screen(synthwaveFragment, this.uniforms),
    pixel: screen(pixelFragment, this.uniforms),
    particles: new THREE.Group(),
    lattice: this.lattice.group,
    mosaic: screen(mosaicFragment, this.uniforms),
  };

  private readonly variations = {
    nebula: new SceneVariations(),
    terrain: new SceneVariations(),
    tunnel: new SceneVariations(),
    pulsar: new SceneVariations(),
    blackHole: new SceneVariations(),
    attractor: new SceneVariations(),
    fractal: new SceneVariations(KISHIMISU_LOOKS),
    ink: new SceneVariations(),
    afterimage: new SceneVariations(),
    synthwave: new SceneVariations(),
    pixel: new SceneVariations(),
    particles: new SceneVariations(),
    lattice: new SceneVariations(),
    mosaic: new SceneVariations(),
  };
  private readonly kickImpact = new BassImpact();

  private readonly cadence = new BarCadence();
  private readonly shuffle = new SceneShuffle(
    Object.keys(this.scenes) as VisualizerScene[],
  );
  private selection: VisualizerSelection = "nebula";
  private bars: SceneBars = 8;
  private activeScene: VisualizerScene = "nebula";
  private elapsed = 0;
  private intensity = 0.9;
  private disposed = false;
  private width = 1;
  private height = 1;
  /** Full pixel ratio for this display, before any scene lowers it. */
  private readonly maxPixelRatio = Math.min(window.devicePixelRatio || 1, 2);
  private readonly resolution = new Map<VisualizerScene, ResolutionGovernor>();

  constructor(canvas: HTMLCanvasElement, width: number, height: number) {
    this.renderer = new THREE.WebGLRenderer({
      canvas,
      antialias: true,
      alpha: false,
      powerPreference: "high-performance",
    });
    this.renderer.setPixelRatio(this.maxPixelRatio);
    this.scene.background = new THREE.Color(0x06080f);
    this.feedback = new FeedbackScene(this.renderer, this.uniforms);
    this.particles = createParticleScene(this.renderer, this.sceneCtx);
    this.scenes.particles.add(this.particles.group);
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
    this.showScene("nebula");
    this.resize(Math.max(1, width), Math.max(1, height));
    this.precompile();
  }

  /**
   * Compile every scene's shaders when the engine starts, rather than on each
   * scene's first frame. With KHR_parallel_shader_compile (WebKit has it on
   * Apple Silicon) the driver compiles them in the background, so switching
   * to a scene for the first time no longer stalls for its shader build.
   */
  private precompile(): void {
    // `compile` walks hidden objects too, so all scenes are covered.
    this.renderer.compileAsync(this.scene, this.camera).catch(() => {
      // Scenes still compile lazily on first render if this fails.
    });
    this.feedback.precompile(this.camera);
  }

  /** The scene on screen, which Shuffle picks for itself. */
  get currentScene(): VisualizerScene {
    return this.activeScene;
  }

  setScene(selection: VisualizerSelection): void {
    if (this.selection === selection) return;
    this.selection = selection;
    this.cadence.reset();
    if (selection === "shuffle") this.shuffle.reset();
    this.showScene(
      selection === "shuffle" ? this.shuffle.next(this.activeScene) : selection,
    );
  }

  /** The current track's audited loudness, or null when it has no audit. */
  setLoudnessReference(reference: LoudnessReference | null): void {
    this.levels.setReference(reference);
  }

  setSceneBars(bars: SceneBars): void {
    if (this.bars === bars) return;
    this.bars = bars;
    this.cadence.reset();
  }

  private showScene(scene: VisualizerScene): void {
    if (
      (scene === "ink" || scene === "afterimage") &&
      scene !== this.activeScene
    ) {
      this.feedback.reset();
      this.scenes[scene].add(this.feedback.mesh);
    }
    if (scene === "pulsar" && this.activeScene !== scene) {
      this.pulsarWaves.reset();
    }
    if (scene === "terrain" && this.activeScene !== scene) {
      this.resetTerrainHistory();
    }
    const changed = this.activeScene !== scene;
    this.activeScene = scene;
    if (changed) {
      this.governor().restartWindow();
      this.applyPixelRatio();
    }
    for (const [id, group] of Object.entries(this.scenes)) {
      group.visible = scene === id;
    }
    if (scene !== "attractor") {
      this.camera.up.set(0, 1, 0);
      this.camera.fov = 58;
      this.camera.updateProjectionMatrix();
    }
  }

  private governor(): ResolutionGovernor {
    let governor = this.resolution.get(this.activeScene);
    if (!governor) {
      governor = new ResolutionGovernor();
      this.resolution.set(this.activeScene, governor);
    }
    return governor;
  }

  /** Renders the active scene at its own resolution step. */
  private applyPixelRatio(): void {
    const ratio = this.maxPixelRatio * this.governor().scale;
    if (Math.abs(this.renderer.getPixelRatio() - ratio) < 1e-3) return;
    this.renderer.setPixelRatio(ratio);
    this.resize(this.width, this.height);
  }

  resize(width: number, height: number): void {
    if (this.disposed || width <= 0 || height <= 0) return;
    this.width = width;
    this.height = height;
    this.camera.aspect = width / height;
    this.camera.updateProjectionMatrix();
    this.renderer.setSize(width, height, false);
    const resolution = this.renderer.getDrawingBufferSize(
      this.uniforms.uResolution.value,
    );
    this.fractal.resize?.(resolution.x, resolution.y);
    this.feedback.resize(resolution.x, resolution.y);
    this.attractor.resize?.(width, height);
  }

  renderFrame(
    dtSec: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
    clock: SceneClock | null = null,
  ): void {
    if (this.disposed) return;
    const dt = Math.min(0.05, Math.max(0.001, dtSec));
    this.elapsed += dt;
    if (this.governor().observe(dtSec)) this.applyPixelRatio();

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
    this.levels.update(dt, frame);
    uniforms.uLoudness.value = this.levels.loudness;
    uniforms.uBassLevel.value = this.levels.bass;
    uniforms.uBass.value = damp(
      uniforms.uBass.value,
      (this.levels.subBass * 0.75 + this.levels.lowMids * 0.25) *
        this.intensity,
      dt,
    );
    uniforms.uMids.value = this.levels.mids;
    uniforms.uHighs.value = this.levels.highs;
    uniforms.uKick.value = this.levels.kick;
    uniforms.uHiHat.value = this.levels.hiHat;
    uniforms.uBrightness.value = this.levels.brightness;
    uniforms.uOnset.value = this.levels.onset;
    uniforms.uSubBass.value = this.levels.subBass;
    this.kickImpact.update(dt, frame);
    uniforms.uKickAge.value = this.kickImpact.age;
    uniforms.uKickStrength.value = this.kickImpact.strength;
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

    const advance = this.cadence.advance(clock, this.bars);
    if (advance && this.selection === "shuffle") {
      this.showScene(this.shuffle.next(this.activeScene));
    }
    const { activeScene } = this;
    if (activeScene in this.variations) {
      const variations =
        this.variations[activeScene as keyof typeof this.variations];
      variations.update(dt, advance && this.selection !== "shuffle");
      if (activeScene === "fractal") {
        this.fractal.setVariation(
          variations.current,
          variations.next,
          variations.blend,
        );
      } else if (activeScene === "attractor") {
        this.attractor.setVariation(
          variations.current,
          variations.next,
          variations.blend,
        );
      } else {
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
    }

    switch (activeScene) {
      case "ink":
      case "afterimage":
        this.feedback.update(activeScene, dt, frame);
        break;
      case "terrain":
        this.updateTerrain(dt, frame);
        break;
      case "tunnel":
        uniforms.uTravel.value +=
          dt *
          ((frame.playing ? 2.0 : 0.3) +
            uniforms.uBass.value * 1.5 +
            this.kickImpact.strength *
              Math.exp(-this.kickImpact.age * 18) *
              1.5);
        break;
      case "blackHole":
        uniforms.uDiskSpin.value +=
          dt *
          (0.48 +
            uniforms.uBass.value * 2 +
            this.kickImpact.strength *
              Math.exp(-this.kickImpact.age * 12) *
              3.5);
        break;
      case "synthwave":
        uniforms.uDrive.value +=
          dt * (frame.playing ? 3.4 + uniforms.uBass.value * 2.4 : 0.65);
        break;
      case "pulsar":
        if (this.pulsarWaves.update(dt, frame, this.levels.loudness)) {
          this.pulsarTexture.needsUpdate = true;
        }
        this.pulsarUniforms.uWaveHead.value = this.pulsarWaves.head;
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
      case "lattice":
        this.lattice.update(
          dt,
          this.elapsed,
          this.intensity,
          frame,
          beat,
          this.sceneCtx,
        );
        break;
      case "particles":
        this.particles.update(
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

  private resetTerrainHistory(): void {
    this.historyBytes.fill(0);
    this.historyHead = -1;
    this.historyTime = 0;
    this.historyFilled = 0;
  }

  private updateTerrain(dt: number, frame: ParsedVisualizerFrame): void {
    const { position } = frame;
    if (
      this.lastTerrainPosition !== null &&
      (position < this.lastTerrainPosition ||
        position - this.lastTerrainPosition > 0.35)
    ) {
      this.resetTerrainHistory();
    }
    this.lastTerrainPosition = position;

    // Hold the landscape still while paused instead of flattening it, so
    // resuming continues from the same terrain.
    if (frame.playing || this.historyHead === -1) {
      // Record time, not render frames, so history spans the same 3.2 seconds
      // on a standard display and a 120 Hz display.
      this.historyTime += frame.playing ? dt : 0;
      while (this.historyTime >= HISTORY_STEP || this.historyHead === -1) {
        this.historyTime = Math.max(0, this.historyTime - HISTORY_STEP);
        this.historyHead = (this.historyHead + 1) % HISTORY_ROWS;
        this.historyBytes.set(
          this.spectrumBytes,
          this.historyHead * SPECTRUM_BINS,
        );
        this.historyFilled = Math.min(HISTORY_ROWS, this.historyFilled + 1);
        this.historyTexture.needsUpdate = true;
      }
      // Until real history reaches the horizon, extend the newest row across
      // the unrecorded distance so the terrain starts full instead of
      // building out from the camera over its first seconds.
      if (this.historyFilled < HISTORY_ROWS) {
        const newest = this.historyHead * SPECTRUM_BINS;
        for (let age = this.historyFilled; age < HISTORY_ROWS; age += 1) {
          const row = (this.historyHead - age + HISTORY_ROWS) % HISTORY_ROWS;
          this.historyBytes.copyWithin(
            row * SPECTRUM_BINS,
            newest,
            newest + SPECTRUM_BINS,
          );
        }
        this.historyTexture.needsUpdate = true;
      }
    }
    this.terrainUniforms.uHead.value = this.historyHead;
    this.terrainUniforms.uScroll.value = this.historyTime / HISTORY_STEP;

    this.camera.position.set(Math.sin(this.elapsed * 0.16) * 2.0, 6.4, 17);
    this.camera.lookAt(0, 1.15, -7.0);
  }

  dispose(): void {
    this.disposed = true;
    this.fractal.dispose();
    this.feedback.dispose();
    this.attractor.dispose();
    this.particles.dispose();
    this.lattice.dispose();
    this.particles.group.removeFromParent();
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
