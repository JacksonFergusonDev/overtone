import * as THREE from "three";
import { FractalMotion } from "./fractalMotion";
import {
  fractalDustVertex,
  fractalGradeFragment,
  fractalWorldFragment,
} from "./fractalShader";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import { disposeWorld, type HdrStage } from "./hdrStage";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";
import type { MusicState } from "./musicMap";

/** Floating 3D dust motes orbiting the fractal monolith in deep space. */
const DUST_COUNT = 10_000;

/**
 * Draws Fractal: a 3D ray-marched sculpted fractal monolith with orbiting
 * atmospheric dust, rendered in linear HDR with multi-level bloom and AgX
 * film grading. `FractalMotion` computes all music reactions and morphing.
 */
export class FractalScene {
  /** Draws the finished picture; add it to the main scene. */
  readonly mesh: THREE.Mesh;
  readonly motion = new FractalMotion();
  private readonly world = new THREE.Scene();
  private readonly own = {
    uNoise: { value: null as THREE.Texture | null },
    uShocks: { value: this.motion.shocks },
    uArcs: { value: this.motion.arcs },
    uGlints: { value: this.motion.hits.glints },
    uDrop: { value: this.motion.drop },

    uBassSwell: { value: 0 },
    uBassPitch: { value: 0.4 },
    uBassPhase: { value: 0 },
    uMidArticulation: { value: 0 },
    uMelodyShift: { value: 0 },
    uHighShimmer: { value: 0 },
    uFlux: { value: 0 },
    uDownbeatPulse: { value: 0 },
    uTension: { value: 0 },
    uDrive: { value: 0 },
    uChamberOpen: { value: 0 },
    uDepthFlow: { value: 0 },
    uOrbitAngle: { value: 0 },

    uFoldScale: { value: this.motion.foldScale },
    uFoldOffset: { value: this.motion.foldOffset },
    uFoldAngles: { value: this.motion.foldAngles },
    uShapeWeights: { value: this.motion.shapeWeights },

    uDeepColor: { value: this.motion.deepColor },
    uMidColor: { value: this.motion.midColor },
    uAccentColor: { value: this.motion.accentColor },

    uCamPos: { value: this.motion.camPos },
    uCamRight: { value: this.motion.camRight },
    uCamUp: { value: this.motion.camUp },
    uCamForward: { value: this.motion.camForward },
    uZoom: { value: 1 },
  };

  constructor(
    private readonly stage: HdrStage,
    shared: Record<string, THREE.IUniform>,
  ) {
    this.own.uNoise.value = stage.noise;
    const uniforms = { ...shared, ...this.own };
    this.world.add(stage.quad(stage.material(fractalWorldFragment, uniforms)));
    this.world.add(stage.particles(DUST_COUNT, fractalDustVertex, uniforms));
    this.mesh = stage.quad(
      stage.material(fractalGradeFragment, {
        ...uniforms,
        uPicture: { value: stage.picture.texture },
        uBloom: { value: stage.bloom },
      }),
    );
  }

  precompile(): void {
    this.stage.precompile(this.world);
  }

  reset(): void {
    this.motion.reset();
  }

  update(
    dt: number,
    events: MusicEvents,
    beat: LiveBeatState,
    levels: AudioLevels,
    frame: ParsedVisualizerFrame,
    music: MusicState | null,
    currentLook: number,
    nextLook: number,
    lookBlend: number,
  ): void {
    const { motion, own } = this;
    motion.update(
      dt,
      events,
      beat,
      levels,
      frame,
      music,
      currentLook,
      nextLook,
      lookBlend,
    );

    own.uBassSwell.value = motion.bassSwell;
    own.uBassPitch.value = motion.bassPitch;
    own.uBassPhase.value = motion.bassPhase % (Math.PI * 2);
    own.uMidArticulation.value = motion.midArticulation;
    own.uMelodyShift.value = motion.melodyShift;
    own.uHighShimmer.value = motion.highShimmer;
    own.uFlux.value = motion.fluxEnergy;
    own.uDownbeatPulse.value = motion.downbeatPulse;
    own.uTension.value = motion.tension;
    own.uDrive.value = motion.drive;
    own.uChamberOpen.value = motion.chamberOpen;
    own.uDepthFlow.value = motion.depthFlow;
    own.uOrbitAngle.value = motion.orbitAngle;
    own.uFoldScale.value = motion.foldScale;
    own.uZoom.value = motion.zoom;

    this.stage.render(this.world);
  }

  dispose(): void {
    this.mesh.removeFromParent();
    (this.mesh.material as THREE.ShaderMaterial).dispose();
    disposeWorld(this.world, this.stage);
  }
}
