import * as THREE from "three";
import { BlackHoleMotion, RING_CELLS } from "./blackHoleMotion";
import {
  blackHoleDropVertex,
  blackHoleDustVertex,
  blackHoleFlareVertex,
  blackHoleGasFragment,
  blackHoleGradeFragment,
  blackHoleJetVertex,
  blackHoleMoteVertex,
  blackHoleRingFragment,
} from "./blackHoleShader";
import { WAVEFORM_SAMPLES } from "./frame";
import { disposeWorld, hdrTarget, type HdrStage } from "./hdrStage";
import { KICK_SLOTS } from "./hitHistory";
import {
  IMAGE_ANGLES,
  IMAGE_DEPTHS,
  RAY_ROWS,
  RAY_STEPS,
  solveLightPaths,
} from "./lightPaths";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";

/** Most pixels along the gas's short side. It is soft, and the costliest part. */
const GAS_SIDE = 1080;

/** Particles per layer. */
const LAYERS = {
  motes: { count: 110_000, vertexShader: blackHoleMoteVertex },
  jets: { count: 60_000, vertexShader: blackHoleJetVertex },
  flares: { count: 45_000, vertexShader: blackHoleFlareVertex },
  drop: { count: 120_000, vertexShader: blackHoleDropVertex },
  dust: { count: 9_000, vertexShader: blackHoleDustVertex },
};

/** A table of smooth values. Half floats blend between texels everywhere. */
function table(values: Float32Array, width: number, height: number) {
  const texture = new THREE.DataTexture(
    Uint16Array.from(values, (v) => THREE.DataUtils.toHalfFloat(v)),
    width,
    height,
    THREE.RedFormat,
    THREE.HalfFloatType,
  );
  texture.minFilter = texture.magFilter = THREE.LinearFilter;
  texture.needsUpdate = true;
  return texture;
}

/**
 * Draws Black Hole: gas and particles around a hole that bends all of their
 * light, in HDR. `BlackHoleMotion` decides what moves and when.
 */
export class BlackHoleScene {
  /** Draws the finished picture; add it to the main scene. */
  readonly mesh: THREE.Mesh;
  readonly motion = new BlackHoleMotion();
  private readonly world = new THREE.Scene();
  private readonly layers: Record<keyof typeof LAYERS, THREE.Points>;
  private readonly kickShapes = new THREE.DataTexture(
    this.motion.hits.bytes,
    WAVEFORM_SAMPLES,
    KICK_SLOTS,
    THREE.RedFormat,
  );
  private readonly ringBytes = new Uint16Array(RING_CELLS * 2);
  private readonly rings = new THREE.DataTexture(
    this.ringBytes,
    RING_CELLS,
    1,
    THREE.RGFormat,
    THREE.HalfFloatType,
  );
  private readonly gas: THREE.WebGLRenderTarget;
  private readonly gasMaterial: THREE.ShaderMaterial;
  private readonly rays: THREE.DataTexture;
  private readonly images: THREE.DataTexture;
  private readonly own = {
    uNoise: { value: null as THREE.Texture | null },
    uRays: { value: null as THREE.Texture | null },
    uImages: { value: null as THREE.Texture | null },
    uKickShapes: { value: this.kickShapes },
    uWaves: { value: this.motion.waves },
    uFlares: { value: this.motion.flares },
    uGlints: { value: this.motion.hits.glints },
    uDrop: { value: this.motion.drop },
    uAxis: { value: this.motion.axis },
    uFlow: { value: 0 },
    uInfall: { value: 0 },
    uZoom: { value: 1 },
    uDrive: { value: 0 },
    uTension: { value: 0 },
    uDrain: { value: 0 },
    uSwell: { value: 0 },
    uRings: { value: this.rings },
    uJet: { value: 0 },
    uJetAge: { value: 10 },
    uDefocus: { value: 0.0042 },
  };

  constructor(
    renderer: THREE.WebGLRenderer,
    private readonly stage: HdrStage,
    shared: Record<string, THREE.IUniform>,
  ) {
    this.kickShapes.minFilter = this.kickShapes.magFilter = THREE.LinearFilter;
    this.kickShapes.needsUpdate = true;
    this.rings.minFilter = this.rings.magFilter = THREE.LinearFilter;
    const { rays, images } = solveLightPaths();
    this.rays = table(rays, RAY_STEPS, RAY_ROWS);
    this.images = table(images, IMAGE_ANGLES, IMAGE_DEPTHS);
    this.own.uNoise.value = stage.noise;
    this.own.uRays.value = this.rays;
    this.own.uImages.value = this.images;
    const uniforms = { ...shared, ...this.own };
    this.gas = hdrTarget(renderer);
    this.gasMaterial = stage.material(blackHoleGasFragment, uniforms);
    this.world.add(
      stage.quad(
        stage.material(blackHoleRingFragment, {
          ...uniforms,
          uGas: { value: this.gas.texture },
        }),
      ),
    );
    const layer = ({ count, vertexShader }: (typeof LAYERS)["motes"]) => {
      const points = stage.particles(count, vertexShader, uniforms);
      this.world.add(points);
      return points;
    };
    this.layers = {
      motes: layer(LAYERS.motes),
      jets: layer(LAYERS.jets),
      flares: layer(LAYERS.flares),
      drop: layer(LAYERS.drop),
      dust: layer(LAYERS.dust),
    };
    this.mesh = stage.quad(
      stage.material(blackHoleGradeFragment, {
        ...uniforms,
        uPicture: { value: stage.picture.texture },
        uBloom: { value: stage.bloom },
      }),
    );
  }

  precompile(): void {
    this.stage.precompile(this.world, [this.gasMaterial]);
  }

  resize(width: number, height: number): void {
    const scale = Math.min(1, GAS_SIDE / Math.min(width, height));
    this.gas.setSize(
      Math.max(2, Math.round(width * scale)),
      Math.max(2, Math.round(height * scale)),
    );
  }

  reset(): void {
    this.motion.reset();
  }

  update(
    dt: number,
    events: MusicEvents,
    levels: AudioLevels,
    waveform: Float32Array,
    looks: THREE.Vector3,
  ): void {
    const { motion, own } = this;
    if (motion.update(dt, events, levels, waveform, looks)) {
      this.kickShapes.needsUpdate = true;
    }
    motion.rings.forEach((value, i) => {
      this.ringBytes[i] = THREE.DataUtils.toHalfFloat(value);
    });
    this.rings.needsUpdate = true;
    own.uFlow.value = motion.flow;
    own.uInfall.value = motion.infall;
    own.uZoom.value = motion.zoom;
    own.uDrive.value = events.drive;
    own.uTension.value = events.tension;
    own.uDrain.value = motion.drain;
    own.uSwell.value = motion.swell;
    own.uJet.value = motion.jet;
    own.uJetAge.value = motion.jetAge;
    this.layers.flares.visible = motion.flares.some(({ z }) => z > 0.002);
    this.layers.drop.visible = motion.drop.y > 0.01 && motion.drop.x < 20;
    this.stage.run(this.gasMaterial, this.gas);
    this.stage.render(this.world);
  }

  dispose(): void {
    this.mesh.removeFromParent();
    (this.mesh.material as THREE.ShaderMaterial).dispose();
    disposeWorld(this.world, this.stage);
    this.gasMaterial.dispose();
    this.gas.dispose();
    this.kickShapes.dispose();
    this.rings.dispose();
    this.rays.dispose();
    this.images.dispose();
  }
}
