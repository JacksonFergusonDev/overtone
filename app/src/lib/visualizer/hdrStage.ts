import * as THREE from "three";
import { screenVertex } from "./cinematicShaders";
import {
  bloomDownFragment,
  bloomUpFragment,
  pointFragment,
} from "./hdrShaders";

/** Samples per side of the tiling noise volume. */
const NOISE_SIZE = 64;
/** How much each bloom level adds, from a tight glow to the widest haze. */
const BLOOM_SHARES = [0.16, 0.13, 0.1, 0.08, 0.06, 0.05];
/** The most particles any one layer may draw. */
const MAX_PARTICLES = 150_000;

/** Four octaves of smooth noise in one volume, so shaders fetch it once. */
function noiseVolume(): THREE.Data3DTexture {
  const size = NOISE_SIZE;
  const sum = new Float32Array(size ** 3);
  for (let cells = 4, weight = 1; cells <= 32; cells *= 2, weight *= 0.5) {
    const lattice = Float32Array.from({ length: cells ** 3 }, Math.random);
    const cell = new Uint8Array(size);
    const next = new Uint8Array(size);
    const blend = new Float32Array(size);
    for (let i = 0; i < size; i += 1) {
      const at = (i * cells) / size;
      cell[i] = Math.floor(at);
      next[i] = (cell[i] + 1) % cells;
      blend[i] = THREE.MathUtils.smoothstep(at - cell[i], 0, 1);
    }
    const corner = (x: number, y: number, z: number) =>
      lattice[x + (y + z * cells) * cells];
    for (let z = 0, i = 0; z < size; z += 1) {
      for (let y = 0; y < size; y += 1) {
        for (let x = 0; x < size; x += 1, i += 1) {
          const { lerp } = THREE.MathUtils;
          const row = (yy: number, zz: number) =>
            lerp(corner(cell[x], yy, zz), corner(next[x], yy, zz), blend[x]);
          const sheet = (zz: number) =>
            lerp(row(cell[y], zz), row(next[y], zz), blend[y]);
          sum[i] += weight * lerp(sheet(cell[z]), sheet(next[z]), blend[z]);
        }
      }
    }
  }
  let low = Infinity;
  let high = -Infinity;
  for (const value of sum) {
    low = Math.min(low, value);
    high = Math.max(high, value);
  }
  const bytes = Uint8Array.from(sum, (v) => ((v - low) / (high - low)) * 255);
  const texture = new THREE.Data3DTexture(bytes, size, size, size);
  texture.format = THREE.RedFormat;
  texture.minFilter = texture.magFilter = THREE.LinearFilter;
  texture.wrapS = texture.wrapT = texture.wrapR = THREE.RepeatWrapping;
  texture.needsUpdate = true;
  return texture;
}

/** An HDR render target, or the closest the GPU can draw to. */
export function hdrTarget(renderer: THREE.WebGLRenderer) {
  return new THREE.WebGLRenderTarget(2, 2, {
    type: renderer.extensions.has("EXT_color_buffer_float")
      ? THREE.HalfFloatType
      : THREE.UnsignedByteType,
    depthBuffer: false,
  });
}

/**
 * Renders a scene in linear HDR and adds bloom, ready for the scene's own
 * grade. One scene is on screen at a time, so they all share this stage's
 * targets, noise, and particle seeds.
 */
export class HdrStage {
  readonly noise = noiseVolume();
  readonly plane = new THREE.PlaneGeometry(2, 2);
  /** The picture without bloom, and the bloom to add to it. */
  readonly picture: THREE.WebGLRenderTarget;
  private readonly camera = new THREE.Camera();
  private readonly pass = new THREE.Scene();
  private readonly passMesh = new THREE.Mesh(this.plane);
  private readonly seeds = new THREE.BufferAttribute(
    Float32Array.from({ length: MAX_PARTICLES * 4 }, Math.random),
    4,
  );
  private readonly down: THREE.WebGLRenderTarget[];
  private readonly up: THREE.WebGLRenderTarget[];
  private readonly shrink = this.material(bloomDownFragment, {
    uSource: { value: null },
    uTexel: { value: new THREE.Vector2() },
    uFirst: { value: 0 },
  });
  private readonly grow = this.material(bloomUpFragment, {
    uSource: { value: null },
    uWider: { value: null },
    uTexel: { value: new THREE.Vector2() },
    uShares: { value: new THREE.Vector2() },
  });

  constructor(private readonly renderer: THREE.WebGLRenderer) {
    this.picture = hdrTarget(renderer);
    this.down = BLOOM_SHARES.map(() => hdrTarget(renderer));
    this.up = BLOOM_SHARES.slice(1).map(() => hdrTarget(renderer));
    this.passMesh.frustumCulled = false;
    this.pass.add(this.passMesh);
  }

  get bloom(): THREE.Texture {
    return this.up[0].texture;
  }

  material(
    fragmentShader: string,
    uniforms: Record<string, THREE.IUniform>,
    vertexShader = screenVertex,
  ): THREE.ShaderMaterial {
    return new THREE.ShaderMaterial({
      vertexShader,
      fragmentShader,
      uniforms,
      depthTest: false,
      depthWrite: false,
      toneMapped: false,
    });
  }

  /** A full-screen quad, drawn before any particles. */
  quad(material: THREE.ShaderMaterial): THREE.Mesh {
    const mesh = new THREE.Mesh(this.plane, material);
    mesh.frustumCulled = false;
    mesh.renderOrder = -1;
    return mesh;
  }

  /**
   * Particles that add their light to the picture. The vertex shader places
   * each one from its `seed`, four random numbers.
   */
  particles(
    count: number,
    vertexShader: string,
    uniforms: Record<string, THREE.IUniform>,
  ): THREE.Points {
    const material = this.material(pointFragment, uniforms, vertexShader);
    material.transparent = true;
    material.blending = THREE.CustomBlending;
    material.blendSrc = THREE.OneFactor;
    material.blendDst = THREE.OneFactor;
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("seed", this.seeds);
    geometry.setDrawRange(0, Math.min(count, MAX_PARTICLES));
    const points = new THREE.Points(geometry, material);
    points.frustumCulled = false;
    return points;
  }

  resize(width: number, height: number): void {
    const size = (target: THREE.WebGLRenderTarget, scale: number) =>
      target.setSize(
        Math.max(2, Math.round(width * scale)),
        Math.max(2, Math.round(height * scale)),
      );
    size(this.picture, 1);
    this.down.forEach((level, i) => size(level, 0.5 ** (i + 1)));
    this.up.forEach((level, i) => size(level, 0.5 ** (i + 1)));
  }

  precompile(world: THREE.Scene, passes: THREE.ShaderMaterial[] = []): void {
    this.renderer.compile(world, this.camera);
    for (const material of [this.shrink, this.grow, ...passes]) {
      this.passMesh.material = material;
      this.renderer.compile(this.pass, this.camera);
    }
  }

  /** Runs one full-screen pass into `to`. */
  run(material: THREE.ShaderMaterial, to: THREE.WebGLRenderTarget): void {
    const before = this.renderer.getRenderTarget();
    this.passMesh.material = material;
    this.renderer.setRenderTarget(to);
    this.renderer.render(this.pass, this.camera);
    this.renderer.setRenderTarget(before);
  }

  /** Draws `world` into `picture`, then its bloom. */
  render(world: THREE.Scene): void {
    const { renderer, down, up } = this;
    const before = renderer.getRenderTarget();
    renderer.setRenderTarget(this.picture);
    renderer.render(world, this.camera);
    renderer.setRenderTarget(before);

    const shrink = this.shrink.uniforms;
    down.forEach((level, i) => {
      const source = i === 0 ? this.picture : down[i - 1];
      shrink.uSource.value = source.texture;
      shrink.uTexel.value.set(1 / source.width, 1 / source.height);
      shrink.uFirst.value = i === 0 ? 1 : 0;
      this.run(this.shrink, level);
    });
    // Each level is its own blur plus everything wider, so the glow has a
    // tight core and a long, soft tail.
    const grow = this.grow.uniforms;
    for (let i = up.length - 1; i >= 0; i -= 1) {
      const widest = i === up.length - 1;
      const wider = widest ? down[i + 1] : up[i + 1];
      grow.uSource.value = down[i].texture;
      grow.uWider.value = wider.texture;
      grow.uTexel.value.set(1 / wider.width, 1 / wider.height);
      grow.uShares.value.set(BLOOM_SHARES[i], widest ? BLOOM_SHARES[i + 1] : 1);
      this.run(this.grow, up[i]);
    }
  }

  dispose(): void {
    this.plane.dispose();
    this.shrink.dispose();
    this.grow.dispose();
    for (const target of [this.picture, ...this.down, ...this.up]) {
      target.dispose();
    }
    this.noise.dispose();
  }
}

/** Frees a world's particles and materials; the stage owns the rest. */
export function disposeWorld(world: THREE.Scene, stage: HdrStage): void {
  world.traverse((object) => {
    if (object instanceof THREE.Points || object instanceof THREE.Mesh) {
      if (object.geometry !== stage.plane) object.geometry.dispose();
      object.material.dispose();
    }
  });
}
