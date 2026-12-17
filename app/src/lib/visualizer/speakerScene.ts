import * as THREE from "three";
import type { ParsedVisualizerFrame } from "./frame";
import { disposeWorld, hdrTarget, type HdrStage } from "./hdrStage";
import { SpeakerCamera, SpeakerMotion } from "./speakerMotion";
import {
  speakerBlurFragment,
  speakerDustVertex,
  speakerFragment,
  speakerGradeFragment,
} from "./speakerShader";

/** Motes of dust in the air in front of the speaker. */
const DUST = 6_000;

/**
 * Draws Speaker: a three-way tower speaker in a dark room, each driver moving
 * with its own band, in HDR with depth of field, bloom, and a film grade.
 * `SpeakerMotion` moves the cones; `SpeakerCamera` frames the three looks.
 */
export class SpeakerScene {
  /** Draws the finished picture; add it to the main scene. */
  readonly mesh: THREE.Mesh;
  readonly motion = new SpeakerMotion();
  readonly camera = new SpeakerCamera();
  private readonly world = new THREE.Scene();
  /** The picture with depth of field, at half size. */
  private readonly blur: THREE.WebGLRenderTarget;
  private readonly blurMaterial: THREE.ShaderMaterial;
  private readonly own = {
    uNoise: { value: null as THREE.Texture | null },
    uCamPos: { value: this.camera.position },
    uCamRight: { value: this.camera.right },
    uCamUp: { value: this.camera.up },
    uCamForward: { value: this.camera.forward },
    uLens: { value: this.camera.lens },
    uKeyPos: { value: this.camera.key },
    uKeyColor: { value: this.camera.keyColor },
    uRimPos: { value: this.camera.rim },
    uRimColor: { value: this.camera.rimColor },
    uTravel: { value: this.motion.travel },
    uDwell: { value: this.motion.dwell },
    uAir: { value: 0 },
  };

  constructor(
    renderer: THREE.WebGLRenderer,
    private readonly stage: HdrStage,
    shared: Record<string, THREE.IUniform>,
  ) {
    this.own.uNoise.value = stage.noise;
    const uniforms = { ...shared, ...this.own };
    this.blur = hdrTarget(renderer);
    this.blurMaterial = stage.material(speakerBlurFragment, {
      ...uniforms,
      uPicture: { value: stage.picture.texture },
    });
    this.world.add(stage.quad(stage.material(speakerFragment, uniforms)));
    const dust = stage.particles(DUST, speakerDustVertex, uniforms);
    // Dust adds light but leaves the depth-of-field blur in alpha alone.
    const material = dust.material as THREE.ShaderMaterial;
    material.blendSrcAlpha = THREE.ZeroFactor;
    material.blendDstAlpha = THREE.OneFactor;
    this.world.add(dust);
    this.mesh = stage.quad(
      stage.material(speakerGradeFragment, {
        ...uniforms,
        uPicture: { value: stage.picture.texture },
        uBlur: { value: this.blur.texture },
        uBloom: { value: stage.bloom },
      }),
    );
  }

  precompile(): void {
    this.stage.precompile(this.world, [this.blurMaterial]);
  }

  resize(width: number, height: number): void {
    this.blur.setSize(
      Math.max(2, Math.round(width / 2)),
      Math.max(2, Math.round(height / 2)),
    );
  }

  reset(): void {
    this.motion.reset();
    this.camera.reset();
  }

  update(dt: number, frame: ParsedVisualizerFrame, looks: THREE.Vector3): void {
    this.motion.update(dt, frame.waveform, frame.bandWaves, frame.playing);
    this.camera.update(dt, looks);
    this.own.uAir.value = this.motion.air;
    this.stage.render(this.world);
    this.stage.run(this.blurMaterial, this.blur);
  }

  dispose(): void {
    this.mesh.removeFromParent();
    (this.mesh.material as THREE.ShaderMaterial).dispose();
    disposeWorld(this.world, this.stage);
    this.blurMaterial.dispose();
    this.blur.dispose();
  }
}
