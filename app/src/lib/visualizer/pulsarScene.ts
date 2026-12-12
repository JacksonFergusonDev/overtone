import * as THREE from "three";
import { screenVertex } from "./cinematicShaders";
import { WAVEFORM_SAMPLES, type LiveBeatState } from "./frame";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";
import { PULSAR_KICKS, PulsarMotion } from "./pulsarMotion";
import {
  pulsarBeamVertex,
  pulsarBloomDownFragment,
  pulsarBloomUpFragment,
  pulsarDiskVertex,
  pulsarDropVertex,
  pulsarDustVertex,
  pulsarFieldVertex,
  pulsarFogFragment,
  pulsarGradeFragment,
  pulsarPointFragment,
  pulsarQuakeVertex,
  pulsarStarFragment,
} from "./pulsarShader";

/** Samples per side of the tiling noise volume. */
const NOISE_SIZE = 64;
/** How much each bloom level adds, from a tight glow to the widest haze. */
const BLOOM_SHARES = [0.16, 0.13, 0.1, 0.08, 0.06, 0.05];
/** Short side of the fog pass in pixels. Fog is smooth, so it needs few. */
const FOG_SIDE = 360;

/** Particles per layer. They share one buffer of random seeds. */
const LAYERS = {
  field: { count: 105_000, vertexShader: pulsarFieldVertex },
  disk: { count: 145_000, vertexShader: pulsarDiskVertex },
  beam: { count: 60_000, vertexShader: pulsarBeamVertex },
  quake: { count: 42_000, vertexShader: pulsarQuakeVertex },
  drop: { count: 130_000, vertexShader: pulsarDropVertex },
  dust: { count: 14_000, vertexShader: pulsarDustVertex },
};
const MAX_PARTICLES = Math.max(...Object.values(LAYERS).map((l) => l.count));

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

/**
 * Draws Pulsar: hundreds of thousands of particles around a star, in HDR with
 * fog, depth of field, and bloom. `PulsarMotion` decides what moves and when.
 */
export class PulsarScene {
  /** Draws the finished picture; add it to the main scene. */
  readonly mesh: THREE.Mesh;
  readonly motion = new PulsarMotion();
  private readonly world = new THREE.Scene();
  private readonly pass = new THREE.Scene();
  private readonly camera = new THREE.Camera();
  private readonly plane = new THREE.PlaneGeometry(2, 2);
  private readonly passMesh = new THREE.Mesh(this.plane);
  private readonly layers: Record<keyof typeof LAYERS, THREE.Points>;
  private readonly noise = noiseVolume();
  private readonly waves = new THREE.DataTexture(
    this.motion.bytes,
    WAVEFORM_SAMPLES,
    PULSAR_KICKS,
    THREE.RedFormat,
  );
  private readonly fog: THREE.WebGLRenderTarget;
  private readonly picture: THREE.WebGLRenderTarget;
  private readonly down: THREE.WebGLRenderTarget[];
  private readonly up: THREE.WebGLRenderTarget[];
  private readonly fogMaterial: THREE.ShaderMaterial;
  private readonly downMaterial: THREE.ShaderMaterial;
  private readonly upMaterial: THREE.ShaderMaterial;
  private readonly materials: THREE.ShaderMaterial[] = [];
  private readonly own = {
    uNoise: { value: this.noise },
    uWaves: { value: this.waves },
    uRings: { value: this.motion.rings },
    uShards: { value: this.motion.shards },
    uGlints: { value: this.motion.glints },
    uQuake: { value: 0 },
    uDrop: { value: this.motion.drop },
    uSpinAxis: { value: this.motion.spinAxis },
    uMagneticAxis: { value: this.motion.magneticAxis },
    uFacing: { value: this.motion.facing },
    uShake: { value: this.motion.shake },
    uTurns: { value: 0 },
    uDiskTurns: { value: 0 },
    uZoom: { value: 1 },
    uDrive: { value: 0 },
    uTension: { value: 0 },
    uFlare: { value: 0 },
    uFlareAge: { value: 10 },
    uSwell: { value: 0 },
    uBassPhase: { value: 0 },
    uBassLobes: { value: 3 },
    uInfall: { value: 0 },
    uDefocus: { value: 0.01 },
  };

  constructor(
    private readonly renderer: THREE.WebGLRenderer,
    shared: Record<string, THREE.IUniform>,
  ) {
    this.waves.minFilter = this.waves.magFilter = THREE.LinearFilter;
    this.waves.needsUpdate = true;
    const target = () =>
      new THREE.WebGLRenderTarget(2, 2, {
        type: renderer.extensions.has("EXT_color_buffer_float")
          ? THREE.HalfFloatType
          : THREE.UnsignedByteType,
        depthBuffer: false,
      });
    this.fog = target();
    this.picture = target();
    this.down = BLOOM_SHARES.map(target);
    this.up = BLOOM_SHARES.slice(1).map(target);

    const uniforms = { ...shared, ...this.own };
    const material = (
      fragmentShader: string,
      extra: Record<string, THREE.IUniform>,
      vertexShader = screenVertex,
    ) => {
      const made = new THREE.ShaderMaterial({
        vertexShader,
        fragmentShader,
        uniforms: extra,
        depthTest: false,
        depthWrite: false,
        toneMapped: false,
      });
      this.materials.push(made);
      return made;
    };
    const blur = () => ({
      uSource: { value: null as THREE.Texture | null },
      uTexel: { value: new THREE.Vector2() },
    });
    this.fogMaterial = material(pulsarFogFragment, uniforms);
    this.downMaterial = material(pulsarBloomDownFragment, {
      ...blur(),
      uFirst: { value: 0 },
    });
    this.upMaterial = material(pulsarBloomUpFragment, {
      ...blur(),
      uWider: { value: null },
      uShares: { value: new THREE.Vector2() },
    });

    const star = new THREE.Mesh(
      this.plane,
      material(pulsarStarFragment, {
        ...uniforms,
        uFog: { value: this.fog.texture },
      }),
    );
    star.renderOrder = -1;
    this.world.add(star);

    const seeds = Float32Array.from({ length: MAX_PARTICLES * 4 }, Math.random);
    const seed = new THREE.BufferAttribute(seeds, 4);
    const layer = ({ count, vertexShader }: (typeof LAYERS)["field"]) => {
      const look = material(pulsarPointFragment, uniforms, vertexShader);
      look.transparent = true;
      look.blending = THREE.CustomBlending;
      look.blendSrc = THREE.OneFactor;
      look.blendDst = THREE.OneFactor;
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute("seed", seed);
      geometry.setDrawRange(0, count);
      const points = new THREE.Points(geometry, look);
      points.frustumCulled = false;
      this.world.add(points);
      return points;
    };
    this.layers = {
      field: layer(LAYERS.field),
      disk: layer(LAYERS.disk),
      beam: layer(LAYERS.beam),
      quake: layer(LAYERS.quake),
      drop: layer(LAYERS.drop),
      dust: layer(LAYERS.dust),
    };
    this.passMesh.frustumCulled = false;
    star.frustumCulled = false;
    this.pass.add(this.passMesh);

    this.mesh = new THREE.Mesh(
      this.plane,
      material(pulsarGradeFragment, {
        ...uniforms,
        uPicture: { value: this.picture.texture },
        uBloom: { value: this.up[0].texture },
      }),
    );
    this.mesh.frustumCulled = false;
  }

  precompile(): void {
    this.renderer.compile(this.world, this.camera);
    for (const made of [this.fogMaterial, this.downMaterial, this.upMaterial]) {
      this.passMesh.material = made;
      this.renderer.compile(this.pass, this.camera);
    }
  }

  resize(width: number, height: number): void {
    const size = (texture: THREE.WebGLRenderTarget, scale: number) =>
      texture.setSize(
        Math.max(2, Math.round(width * scale)),
        Math.max(2, Math.round(height * scale)),
      );
    size(this.picture, 1);
    size(this.fog, Math.min(1, FOG_SIDE / Math.min(width, height)));
    this.down.forEach((level, i) => size(level, 0.5 ** (i + 1)));
    this.up.forEach((level, i) => size(level, 0.5 ** (i + 1)));
  }

  reset(): void {
    this.motion.reset();
  }

  update(
    dt: number,
    events: MusicEvents,
    beat: LiveBeatState,
    levels: AudioLevels,
    waveform: Float32Array,
    looks: THREE.Vector3,
  ): void {
    const { motion, own } = this;
    if (motion.update(dt, events, beat, levels, waveform, looks)) {
      this.waves.needsUpdate = true;
    }
    own.uTurns.value = motion.turns % 1;
    own.uDiskTurns.value = motion.diskTurns;
    own.uZoom.value = motion.zoom;
    own.uDrive.value = events.drive;
    own.uTension.value = events.tension;
    own.uFlare.value = motion.flare;
    own.uFlareAge.value = motion.flareAge;
    own.uSwell.value = motion.swell;
    own.uQuake.value = motion.quake;
    own.uBassPhase.value = motion.bassPhase % (Math.PI * 2);
    own.uBassLobes.value = motion.bassLobes;
    own.uInfall.value = motion.infall;
    // Breakdowns open the aperture; a build pulls everything into focus.
    own.uDefocus.value =
      0.01 + (1 - events.drive) * 0.007 - events.tension * 0.006;
    this.layers.quake.visible = motion.shards.some((shard) => shard.z > 0.002);
    this.layers.drop.visible = motion.drop.y > 0.01 && motion.drop.x < 20;
    this.draw();
  }

  private run(material: THREE.ShaderMaterial, to: THREE.WebGLRenderTarget) {
    this.passMesh.material = material;
    this.renderer.setRenderTarget(to);
    this.renderer.render(this.pass, this.camera);
  }

  private draw(): void {
    const { renderer, down, up, downMaterial, upMaterial } = this;
    const screenTarget = renderer.getRenderTarget();
    const autoClear = renderer.autoClear;
    renderer.autoClear = true;
    this.run(this.fogMaterial, this.fog);
    renderer.setRenderTarget(this.picture);
    renderer.render(this.world, this.camera);

    const shrink = downMaterial.uniforms;
    down.forEach((level, i) => {
      const source = i === 0 ? this.picture : down[i - 1];
      shrink.uSource.value = source.texture;
      shrink.uTexel.value.set(1 / source.width, 1 / source.height);
      shrink.uFirst.value = i === 0 ? 1 : 0;
      this.run(downMaterial, level);
    });
    // Each level is its own blur plus everything wider, so the glow has a
    // tight core and a long, soft tail.
    const grow = upMaterial.uniforms;
    for (let i = up.length - 1; i >= 0; i -= 1) {
      const widest = i === up.length - 1;
      const wider = widest ? down[i + 1] : up[i + 1];
      grow.uSource.value = down[i].texture;
      grow.uWider.value = wider.texture;
      grow.uTexel.value.set(1 / wider.width, 1 / wider.height);
      grow.uShares.value.set(BLOOM_SHARES[i], widest ? BLOOM_SHARES[i + 1] : 1);
      this.run(upMaterial, up[i]);
    }
    renderer.autoClear = autoClear;
    renderer.setRenderTarget(screenTarget);
  }

  dispose(): void {
    this.mesh.removeFromParent();
    this.plane.dispose();
    for (const points of Object.values(this.layers)) points.geometry.dispose();
    for (const made of this.materials) made.dispose();
    for (const to of [this.fog, this.picture, ...this.down, ...this.up]) {
      to.dispose();
    }
    this.noise.dispose();
    this.waves.dispose();
  }
}
