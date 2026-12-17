import * as THREE from "three";
import { WAVEFORM_SAMPLES, type ParsedVisualizerFrame } from "./frame";
import { disposeWorld, hdrTarget, type HdrStage } from "./hdrStage";
import {
  OSCILLOSCOPE_ROWS,
  OscilloscopeTrace,
  phosphorKeep,
} from "./oscilloscope";
import {
  oscilloscopeBeamFragment,
  oscilloscopeFaceFragment,
  oscilloscopeGlowFragment,
  oscilloscopeGradeFragment,
} from "./oscilloscopeShader";

/** How bright the afterglow is next to the live beam. */
const AFTERGLOW = 0.5;
/** The afterglow is soft, so it is kept at half the picture's size. */
const GLOW_SCALE = 0.5;

/**
 * Draws Oscilloscope: a beam on a CRT face, in HDR with a phosphor that keeps
 * an afterglow, bloom, and a film grade. `OscilloscopeTrace` turns the audio
 * into the traces it draws.
 */
export class OscilloscopeScene {
  /** Draws the finished picture; add it to the main scene. */
  readonly mesh: THREE.Mesh;
  readonly trace = new OscilloscopeTrace();
  private readonly world = new THREE.Scene();
  private readonly signal = new THREE.DataTexture(
    this.trace.bytes,
    WAVEFORM_SAMPLES,
    OSCILLOSCOPE_ROWS,
    THREE.RedFormat,
  );
  private readonly beam: THREE.WebGLRenderTarget;
  /** Last frame's afterglow and this frame's, swapped every frame. */
  private glow: [THREE.WebGLRenderTarget, THREE.WebGLRenderTarget];
  private readonly beamMaterial: THREE.ShaderMaterial;
  private readonly glowMaterial: THREE.ShaderMaterial;
  private readonly own = {
    uOscilloscope: { value: this.signal },
    uPartials: { value: this.trace.partials },
    uDeconSpread: { value: 0 },
    uReach: { value: this.trace.reach },
    uBeam: { value: null as THREE.Texture | null },
    uPrevious: { value: null as THREE.Texture | null },
    uGlow: { value: null as THREE.Texture | null },
    uKeep: { value: 0 },
    uAfterglow: { value: AFTERGLOW },
  };
  /** Set when the afterglow must start from black on the next frame. */
  private dark = true;

  constructor(
    private readonly renderer: THREE.WebGLRenderer,
    private readonly stage: HdrStage,
    shared: Record<string, THREE.IUniform>,
  ) {
    this.signal.minFilter = this.signal.magFilter = THREE.LinearFilter;
    this.trace.reset();
    this.signal.needsUpdate = true;
    this.beam = hdrTarget(renderer);
    this.glow = [hdrTarget(renderer), hdrTarget(renderer)];
    for (const target of [this.beam, ...this.glow]) {
      target.texture.minFilter = target.texture.magFilter = THREE.LinearFilter;
    }
    this.own.uBeam.value = this.beam.texture;
    const uniforms = { ...shared, ...this.own };
    this.beamMaterial = stage.material(oscilloscopeBeamFragment, uniforms);
    this.glowMaterial = stage.material(oscilloscopeGlowFragment, uniforms);
    this.world.add(
      stage.quad(stage.material(oscilloscopeFaceFragment, uniforms)),
    );
    this.mesh = stage.quad(
      stage.material(oscilloscopeGradeFragment, {
        ...uniforms,
        uPicture: { value: stage.picture.texture },
        uBloom: { value: stage.bloom },
      }),
    );
  }

  precompile(): void {
    this.stage.precompile(this.world, [this.beamMaterial, this.glowMaterial]);
  }

  resize(width: number, height: number): void {
    this.beam.setSize(Math.max(2, width), Math.max(2, height));
    for (const target of this.glow) {
      target.setSize(
        Math.max(2, Math.round(width * GLOW_SCALE)),
        Math.max(2, Math.round(height * GLOW_SCALE)),
      );
    }
    this.dark = true;
  }

  /** Starts over with a flat trace and dark glass. */
  reset(): void {
    this.trace.reset();
    this.own.uDeconSpread.value = 0;
    this.signal.needsUpdate = true;
    this.dark = true;
  }

  update(dt: number, frame: ParsedVisualizerFrame, classicLook: boolean): void {
    const { trace, own } = this;
    trace.update(
      dt,
      frame.waveform,
      frame.playing,
      frame.bandWaves,
      frame.partials,
      classicLook,
    );
    own.uDeconSpread.value = trace.deconSpread;
    this.signal.needsUpdate = true;

    this.stage.run(this.beamMaterial, this.beam);
    if (this.dark) {
      this.clearGlow();
      this.dark = false;
    }
    const [previous, next] = this.glow;
    own.uPrevious.value = previous.texture;
    own.uKeep.value = phosphorKeep(dt);
    this.stage.run(this.glowMaterial, next);
    own.uGlow.value = next.texture;
    this.glow = [next, previous];
    this.stage.render(this.world);
  }

  private clearGlow(): void {
    const { renderer } = this;
    const before = renderer.getRenderTarget();
    const color = renderer.getClearColor(new THREE.Color());
    const alpha = renderer.getClearAlpha();
    renderer.setClearColor(0x000000, 1);
    for (const target of this.glow) {
      renderer.setRenderTarget(target);
      renderer.clear(true, false, false);
    }
    renderer.setClearColor(color, alpha);
    renderer.setRenderTarget(before);
  }

  dispose(): void {
    this.mesh.removeFromParent();
    (this.mesh.material as THREE.ShaderMaterial).dispose();
    disposeWorld(this.world, this.stage);
    this.beamMaterial.dispose();
    this.glowMaterial.dispose();
    this.beam.dispose();
    for (const target of this.glow) target.dispose();
    this.signal.dispose();
  }
}
