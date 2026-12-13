import * as THREE from "three";
import { screenVertex } from "./cinematicShaders";
import { feedbackDisplayFragment, inkFragment } from "./feedbackShaders";
import type { ParsedVisualizerFrame } from "./frame";

export class FeedbackScene {
  readonly mesh: THREE.Mesh;
  private readonly simulation = new THREE.Scene();
  private readonly camera = new THREE.Camera();
  private readonly plane = new THREE.PlaneGeometry(2, 2);
  private readTarget: THREE.WebGLRenderTarget;
  private writeTarget: THREE.WebGLRenderTarget;
  private readonly pass: THREE.Mesh<THREE.PlaneGeometry, THREE.ShaderMaterial>;
  private readonly display: THREE.ShaderMaterial;
  private readonly inputs = {
    uResolution: { value: new THREE.Vector2(1, 1) },
    uPrevious: { value: null as THREE.Texture | null },
    uDelta: { value: 0 },
    uReset: { value: 1 },
    uRunning: { value: 0 },
    uQuantize: { value: 0 },
  };
  private resetPending = true;
  private lastPosition: number | null = null;

  constructor(
    private readonly renderer: THREE.WebGLRenderer,
    sceneUniforms: Record<string, THREE.IUniform>,
  ) {
    const floatColor = renderer.extensions.has("EXT_color_buffer_float");
    const targetOptions = {
      type: floatColor ? THREE.HalfFloatType : THREE.UnsignedByteType,
      minFilter: THREE.LinearFilter,
      magFilter: THREE.LinearFilter,
      depthBuffer: false,
    };
    this.readTarget = new THREE.WebGLRenderTarget(1, 1, targetOptions);
    this.writeTarget = new THREE.WebGLRenderTarget(1, 1, targetOptions);
    this.inputs.uQuantize.value = floatColor ? 0 : 1;

    const uniforms = { ...sceneUniforms, ...this.inputs };
    const material = (fragmentShader: string) =>
      new THREE.ShaderMaterial({
        vertexShader: screenVertex,
        fragmentShader,
        uniforms,
        depthTest: false,
        depthWrite: false,
        toneMapped: false,
      });

    this.pass = new THREE.Mesh(this.plane, material(inkFragment));
    this.pass.frustumCulled = false;
    this.simulation.add(this.pass);

    this.display = material(feedbackDisplayFragment);
    this.display.uniforms = {
      ...sceneUniforms,
      uImage: { value: this.readTarget.texture },
    };
    this.mesh = new THREE.Mesh(this.plane, this.display);
    this.mesh.frustumCulled = false;
  }

  /** Start compiling the simulation pass and the display shader. */
  precompile(camera: THREE.Camera): void {
    this.renderer.compile(this.simulation, this.camera);
    this.renderer.compile(this.mesh, camera, this.simulation);
  }

  resize(width: number, height: number): void {
    const scale = Math.min(0.64, 960 / Math.max(width, height));
    const w = Math.max(1, Math.round(width * scale));
    const h = Math.max(1, Math.round(height * scale));
    if (w === this.readTarget.width && h === this.readTarget.height) return;
    this.readTarget.setSize(w, h);
    this.writeTarget.setSize(w, h);
    this.inputs.uResolution.value.set(w, h);
    this.reset();
  }

  reset(): void {
    this.resetPending = true;
    this.lastPosition = null;
  }

  update(dt: number, frame: ParsedVisualizerFrame): void {
    const pos = frame.position;
    if (
      this.lastPosition !== null &&
      (pos < this.lastPosition || pos - this.lastPosition > 0.35)
    ) {
      this.reset();
    }
    this.lastPosition = pos;
    this.inputs.uPrevious.value = this.readTarget.texture;
    this.inputs.uDelta.value = dt;
    this.inputs.uReset.value = this.resetPending ? 1 : 0;
    this.inputs.uRunning.value = frame.playing ? 1 : 0;

    const previousTarget = this.renderer.getRenderTarget();
    this.renderer.setRenderTarget(this.writeTarget);
    try {
      this.renderer.render(this.simulation, this.camera);
    } finally {
      this.renderer.setRenderTarget(previousTarget);
    }
    [this.readTarget, this.writeTarget] = [this.writeTarget, this.readTarget];
    this.resetPending = false;
    this.display.uniforms.uImage.value = this.readTarget.texture;
  }

  dispose(): void {
    this.mesh.removeFromParent();
    this.plane.dispose();
    this.readTarget.dispose();
    this.writeTarget.dispose();
    this.pass.material.dispose();
    this.display.dispose();
  }
}
