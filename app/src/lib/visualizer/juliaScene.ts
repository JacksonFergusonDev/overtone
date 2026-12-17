import * as THREE from "three";
import { WAVEFORM_SAMPLES } from "./frame";
import { JuliaMotion } from "./juliaMotion";
import {
  juliaBodyFragment,
  juliaDustVertex,
  juliaEchoFragment,
  juliaGradeFragment,
} from "./juliaShader";
import { disposeWorld, hdrTarget, type HdrStage } from "./hdrStage";
import { KICK_SLOTS } from "./hitHistory";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";

/** Short side of the echo pass in pixels. It is far out of focus. */
const ECHO_SIDE = 320;
const DUST = 1_800;

/**
 * Draws Julia: a Julia set as one thread of light around a dark body, in
 * HDR with bloom. `JuliaMotion` decides what moves and when.
 */
export class JuliaScene {
  /** Draws the finished picture; add it to the main scene. */
  readonly mesh: THREE.Mesh;
  readonly motion = new JuliaMotion();
  private readonly world = new THREE.Scene();
  private readonly kickShapes = new THREE.DataTexture(
    this.motion.hits.bytes,
    WAVEFORM_SAMPLES,
    KICK_SLOTS,
    THREE.RedFormat,
  );
  private readonly echo: THREE.WebGLRenderTarget;
  private readonly echoMaterial: THREE.ShaderMaterial;
  private readonly own = {
    uC: { value: this.motion.c },
    uMu: { value: this.motion.mu },
    uSeries: { value: this.motion.series },
    uSpan: { value: 3 },
    uRotation: { value: 0 },
    uSpin: { value: 0 },
    uMiddle: { value: 0 },
    uDeep: { value: this.motion.deep },
    uHot: { value: this.motion.hot },
    uPale: { value: this.motion.pale },
    uKickShapes: { value: this.kickShapes },
    uWaves: { value: this.motion.waves },
    uFlares: { value: this.motion.flares },
    uGlints: { value: this.motion.hits.glints },
    uRing: { value: this.motion.ring },
    uDrop: { value: this.motion.drop },
    uSwell: { value: 0 },
    uBassPhase: { value: 0 },
    uTension: { value: 0 },
    uDrain: { value: 0 },
    uGlow: { value: 0 },
  };

  constructor(
    renderer: THREE.WebGLRenderer,
    private readonly stage: HdrStage,
    shared: Record<string, THREE.IUniform>,
  ) {
    this.kickShapes.minFilter = this.kickShapes.magFilter = THREE.LinearFilter;
    this.kickShapes.needsUpdate = true;
    const uniforms = { ...shared, ...this.own };
    this.echo = hdrTarget(renderer);
    this.echo.texture.minFilter = this.echo.texture.magFilter =
      THREE.LinearFilter;
    this.echoMaterial = stage.material(juliaEchoFragment, uniforms);
    this.world.add(
      stage.quad(
        stage.material(juliaBodyFragment, {
          ...uniforms,
          uEcho: { value: this.echo.texture },
        }),
      ),
    );
    this.world.add(stage.particles(DUST, juliaDustVertex, uniforms));
    this.mesh = stage.quad(
      stage.material(juliaGradeFragment, {
        ...uniforms,
        uPicture: { value: stage.picture.texture },
        uBloom: { value: stage.bloom },
      }),
    );
  }

  precompile(): void {
    this.stage.precompile(this.world, [this.echoMaterial]);
  }

  resize(width: number, height: number): void {
    const scale = Math.min(1, ECHO_SIDE / Math.min(width, height));
    this.echo.setSize(
      Math.max(2, Math.round(width * scale)),
      Math.max(2, Math.round(height * scale)),
    );
  }

  reset(): void {
    this.motion.reset();
  }

  /** `look` is the look to show, or to move toward. */
  update(
    dt: number,
    events: MusicEvents,
    levels: AudioLevels,
    waveform: Float32Array,
    look: number,
  ): void {
    const { motion, own } = this;
    if (motion.update(dt, events, levels, waveform, look)) {
      this.kickShapes.needsUpdate = true;
    }
    own.uSpan.value = motion.span / motion.zoom;
    own.uRotation.value = motion.rotation;
    own.uSpin.value = motion.spin;
    own.uMiddle.value = motion.middle;
    own.uSwell.value = motion.swell;
    own.uBassPhase.value = motion.bassPhase;
    own.uTension.value = events.tension;
    own.uDrain.value = motion.drain;
    own.uGlow.value = motion.glow;
    this.stage.run(this.echoMaterial, this.echo);
    this.stage.render(this.world);
  }

  dispose(): void {
    this.mesh.removeFromParent();
    (this.mesh.material as THREE.ShaderMaterial).dispose();
    disposeWorld(this.world, this.stage);
    this.echoMaterial.dispose();
    this.echo.dispose();
    this.kickShapes.dispose();
  }
}
