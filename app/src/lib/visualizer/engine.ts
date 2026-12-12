import * as THREE from "three";
import type {
  VisualizerScene,
  VisualizerSelection,
} from "../../store/visualizer";
import { blackHoleFragment } from "./astronomyShaders";
import { CathedralScene } from "./cathedral";
import { coreFragment, screenVertex, tunnelFragment } from "./cinematicShaders";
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
  WAVEFORM_SAMPLES,
  type LiveBeatState,
  type ParsedVisualizerFrame,
} from "./frame";
import {
  OSCILLOSCOPE_ROWS,
  OscilloscopeTrace,
  oscilloscopeFragment,
} from "./oscilloscope";
import { MusicEvents } from "./musicEvents";
import { PULSAR_KICKS, PULSAR_NOISE_SIZE, PulsarMotion } from "./pulsarMotion";
import { pulsarFragment } from "./pulsarShader";
import {
  mosaicFragment,
  pixelFragment,
  synthwaveFragment,
} from "./retroShaders";
import type { MusicState } from "./musicMap";
import { ResolutionGovernor } from "./resolution";
import { subwooferFragment } from "./subwoofer";
import type { SceneContext } from "./scene";
import {
  BarCadence,
  SceneShuffle,
  SceneVariations,
  BassImpact,
  type SceneBars,
  type SceneClock,
} from "./sceneMotion";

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

/** Random bytes that tile, for shaders to interpolate into smooth noise. */
function noiseTexture(size: number): THREE.DataTexture {
  const bytes = Uint8Array.from({ length: size * size }, () =>
    Math.floor(Math.random() * 256),
  );
  const texture = signalTexture(bytes, size, size);
  texture.wrapS = THREE.RepeatWrapping;
  texture.wrapT = THREE.RepeatWrapping;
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
  private readonly cathedral: CathedralScene;
  private readonly scene = new THREE.Scene();
  private readonly camera = new THREE.PerspectiveCamera(58, 1, 0.1, 160);
  private readonly spectrumBytes = new Uint8Array(SPECTRUM_BINS);
  private readonly smoothedSpectrum = new Float32Array(SPECTRUM_BINS);
  private readonly spectrumTexture = signalTexture(
    this.spectrumBytes,
    SPECTRUM_BINS,
    1,
  );

  private readonly primaryColor = new THREE.Color(0x22d3ee);
  private readonly secondaryColor = new THREE.Color(0x6366f1);
  private readonly accentColor = new THREE.Color(0xa5f3fc);
  private readonly targetColor = new THREE.Color();
  private readonly nextColor = new THREE.Color();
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
    uVocal: { value: 0 },
    uDrums: { value: 0 },
    uBassLine: { value: 0 },
    uOther: { value: 0 },
    uAnticipation: { value: 0 },
    uRelease: { value: 0 },
    uSpectrum: { value: this.spectrumTexture },
    uPrimary: { value: this.primaryColor },
    uSecondary: { value: this.secondaryColor },
    uAccent: { value: this.accentColor },
  };
  private readonly events = new MusicEvents();
  private readonly pulsar = new PulsarMotion();
  private readonly pulsarTexture = signalTexture(
    this.pulsar.bytes,
    WAVEFORM_SAMPLES,
    PULSAR_KICKS,
  );
  private readonly pulsarNoise = noiseTexture(PULSAR_NOISE_SIZE);
  private readonly pulsarUniforms = {
    ...this.uniforms,
    uWaves: { value: this.pulsarTexture },
    uNoise: { value: this.pulsarNoise },
    uRings: { value: this.pulsar.rings },
    uBolts: { value: this.pulsar.bolts },
    uLiveBolts: { value: 0 },
    uShards: { value: this.pulsar.shards },
    uGlints: { value: this.pulsar.glints },
    uStrings: { value: this.pulsar.strings },
    uQuake: { value: 0 },
    uDrop: { value: this.pulsar.drop },
    uSpinAxis: { value: this.pulsar.spinAxis },
    uMagneticAxis: { value: this.pulsar.magneticAxis },
    uFacing: { value: this.pulsar.facing },
    uShake: { value: this.pulsar.shake },
    uTurns: { value: 0 },
    uZoom: { value: 1 },
    uDrive: { value: 0 },
    uTension: { value: 0 },
    uFlare: { value: 0 },
    uFlareAge: { value: 10 },
    uSwell: { value: 0 },
    uBassLobes: { value: 3 },
    uInfall: { value: 0 },
  };
  private readonly oscilloscopeTrace = new OscilloscopeTrace();
  private readonly oscilloscopeTexture = signalTexture(
    this.oscilloscopeTrace.bytes,
    WAVEFORM_SAMPLES,
    OSCILLOSCOPE_ROWS,
  );
  private readonly oscilloscopeUniforms = {
    ...this.uniforms,
    uOscilloscope: { value: this.oscilloscopeTexture },
    uPartials: { value: this.oscilloscopeTrace.partials },
    uDeconSpread: { value: 0 },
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
  private readonly particles: ReturnType<typeof createParticleScene>;
  private readonly lattice = createLatticeScene(this.sceneCtx);
  private readonly scenes: Record<VisualizerScene, THREE.Object3D> = {
    nebula: screen(coreFragment, this.uniforms),
    tunnel: screen(tunnelFragment, this.uniforms),
    fractal: this.fractal.group,
    blackHole: screen(blackHoleFragment, this.uniforms),
    pulsar: screen(pulsarFragment, this.pulsarUniforms),
    ink: new THREE.Group(),
    afterimage: new THREE.Group(),
    synthwave: screen(synthwaveFragment, this.uniforms),
    pixel: screen(pixelFragment, this.uniforms),
    particles: new THREE.Group(),
    lattice: this.lattice.group,
    mosaic: screen(mosaicFragment, this.uniforms),
    oscilloscope: screen(oscilloscopeFragment, this.oscilloscopeUniforms),
    subwoofer: screen(subwooferFragment, this.uniforms),
    cathedral: new THREE.Group(),
  };

  private readonly variations = {
    nebula: new SceneVariations(),
    tunnel: new SceneVariations(),
    pulsar: new SceneVariations(),
    blackHole: new SceneVariations(),
    fractal: new SceneVariations(KISHIMISU_LOOKS),
    ink: new SceneVariations(),
    afterimage: new SceneVariations(),
    synthwave: new SceneVariations(),
    pixel: new SceneVariations(),
    particles: new SceneVariations(),
    lattice: new SceneVariations(),
    mosaic: new SceneVariations(),
    oscilloscope: new SceneVariations(),
    subwoofer: new SceneVariations(),
    cathedral: new SceneVariations(),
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
    this.cathedral = new CathedralScene(this.renderer, this.uniforms);
    this.scenes.cathedral.add(this.cathedral.mesh);
    this.particles = createParticleScene(this.renderer, this.sceneCtx);
    this.scenes.particles.add(this.particles.group);
    this.oscilloscopeTrace.reset();
    this.oscilloscopeTexture.needsUpdate = true;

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
    this.cathedral.precompile(this.camera);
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
    if (scene === "cathedral" && this.activeScene !== scene) {
      this.cathedral.reset();
    }
    if (scene === "pulsar" && this.activeScene !== scene) {
      this.pulsar.reset();
    }
    if (scene === "oscilloscope" && this.activeScene !== scene) {
      this.oscilloscopeTrace.reset();
      this.oscilloscopeUniforms.uDeconSpread.value = 0;
      this.oscilloscopeTexture.needsUpdate = true;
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
    this.cathedral.resize(resolution.x, resolution.y);
  }

  renderFrame(
    dtSec: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
    clock: SceneClock | null = null,
    music: MusicState | null = null,
  ): void {
    if (this.disposed) return;
    const dt = Math.min(0.05, Math.max(0.001, dtSec));
    this.elapsed += dt;
    if (this.governor().observe(dtSec)) this.applyPixelRatio();

    const palette = SECTION_PALETTES[beat.section?.kind ?? "verse"];
    // Over the run-up to the next section, lean toward its palette so the
    // change lands as an arrival rather than a cut.
    const lean = music?.next ? Math.min(0.6, music.anticipation * 0.6) : 0;
    const upcoming = SECTION_PALETTES[music?.next?.kind ?? "verse"];
    const blend = 1 - Math.exp(-dt * 2.4);
    const target = (from: number, to: number) =>
      this.targetColor.setHex(from).lerp(this.nextColor.setHex(to), lean);
    this.primaryColor.lerp(target(palette.primary, upcoming.primary), blend);
    this.secondaryColor.lerp(
      target(palette.secondary, upcoming.secondary),
      blend,
    );
    this.accentColor.lerp(target(palette.accent, upcoming.accent), blend);
    const intensity =
      palette.intensity + (upcoming.intensity - palette.intensity) * lean;
    this.intensity += (intensity - this.intensity) * blend;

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
    this.events.update(dt, frame, beat, music);
    this.updateMusic(dt, frame.playing ? music : null);
    // The beat grid runs through breakdowns; with a map, pulse only as
    // strongly as the drums are playing so the rhythm layer drops out.
    const rhythm = music
      ? 0.15 + 0.85 * THREE.MathUtils.smoothstep(music.drums, 0.08, 0.4)
      : 1;
    uniforms.uBeat.value = damp(
      uniforms.uBeat.value,
      frame.playing ? beat.beatPulse * rhythm : 0,
      dt,
    );
    uniforms.uDownbeat.value = damp(
      uniforms.uDownbeat.value,
      frame.playing
        ? Math.max(beat.downbeatPulse * rhythm, uniforms.uRelease.value)
        : 0,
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
      case "cathedral":
        this.cathedral.update(dt, frame, beat, this.levels);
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
        if (advance) this.pulsar.reseed();
        this.updatePulsar(dt, beat, frame.waveform);
        break;
      case "oscilloscope":
        this.oscilloscopeTrace.update(
          dt,
          frame.waveform,
          frame.playing,
          frame.bandWaves,
          frame.partials,
          uniforms.uVariants.value.z > 0.99,
        );
        this.oscilloscopeUniforms.uDeconSpread.value =
          this.oscilloscopeTrace.deconSpread;
        this.oscilloscopeTexture.needsUpdate = true;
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
    }

    this.renderer.render(this.scene, this.camera);
  }

  private updatePulsar(
    dt: number,
    beat: LiveBeatState,
    waveform: Float32Array,
  ): void {
    const { pulsar, events } = this;
    const u = this.pulsarUniforms;
    const looks = this.uniforms.uVariants.value;
    if (pulsar.update(dt, events, beat, this.levels, waveform, looks)) {
      this.pulsarTexture.needsUpdate = true;
    }
    u.uTurns.value = pulsar.turns % 1;
    u.uZoom.value = pulsar.zoom;
    u.uDrive.value = events.drive;
    u.uTension.value = events.tension;
    u.uFlare.value = pulsar.flare;
    u.uFlareAge.value = pulsar.flareAge;
    u.uSwell.value = pulsar.swell;
    u.uQuake.value = pulsar.quake;
    u.uLiveBolts.value = pulsar.liveBolts;
    u.uBassLobes.value = pulsar.bassLobes;
    u.uInfall.value = pulsar.infall;
  }

  /** Eases the map's layers toward the playhead; all zero without a map. */
  private updateMusic(dt: number, music: MusicState | null): void {
    const u = this.uniforms;
    const ease = (current: number, target: number, seconds: number) =>
      THREE.MathUtils.damp(current, target, 1 / seconds, dt);
    u.uVocal.value = ease(u.uVocal.value, music?.vocal ?? 0, 0.25);
    u.uDrums.value = ease(u.uDrums.value, music?.drums ?? 0, 0.15);
    u.uBassLine.value = ease(u.uBassLine.value, music?.bass ?? 0, 0.15);
    u.uOther.value = ease(u.uOther.value, music?.other ?? 0, 0.25);
    u.uAnticipation.value = ease(
      u.uAnticipation.value,
      music?.anticipation ?? 0,
      0.08,
    );
    // The release is already a decay; follow it without lag.
    u.uRelease.value = music?.release ?? 0;
  }

  dispose(): void {
    this.disposed = true;
    this.fractal.dispose();
    this.feedback.dispose();
    this.cathedral.dispose();
    this.particles.dispose();
    this.lattice.dispose();
    this.particles.group.removeFromParent();
    this.fractal.group.removeFromParent();
    this.spectrumTexture.dispose();
    this.pulsarTexture.dispose();
    this.pulsarNoise.dispose();
    this.oscilloscopeTexture.dispose();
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
