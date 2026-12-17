import * as THREE from "three";
import { WAVEFORM_SAMPLES, type LiveBeatState } from "./frame";
import { disposeWorld, hdrTarget, type HdrStage } from "./hdrStage";
import { KICK_SLOTS } from "./hitHistory";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";
import { PulsarMotion } from "./pulsarMotion";
import {
  pulsarBeamVertex,
  pulsarDiskVertex,
  pulsarDropVertex,
  pulsarDustVertex,
  pulsarFieldVertex,
  pulsarFogFragment,
  pulsarGradeFragment,
  pulsarQuakeVertex,
  pulsarStarFragment,
} from "./pulsarShader";

/** Short side of the fog pass in pixels. Fog is smooth, so it needs few. */
const FOG_SIDE = 360;

/** Particles per layer. */
const LAYERS = {
  field: { count: 105_000, vertexShader: pulsarFieldVertex },
  disk: { count: 145_000, vertexShader: pulsarDiskVertex },
  beam: { count: 60_000, vertexShader: pulsarBeamVertex },
  quake: { count: 42_000, vertexShader: pulsarQuakeVertex },
  drop: { count: 130_000, vertexShader: pulsarDropVertex },
  dust: { count: 14_000, vertexShader: pulsarDustVertex },
};

/**
 * Draws Pulsar: hundreds of thousands of particles around a star, in HDR with
 * fog, depth of field, and bloom. `PulsarMotion` decides what moves and when.
 */
export class PulsarScene {
  /** Draws the finished picture; add it to the main scene. */
  readonly mesh: THREE.Mesh;
  readonly motion = new PulsarMotion();
  private readonly world = new THREE.Scene();
  private readonly layers: Record<keyof typeof LAYERS, THREE.Points>;
  private readonly waves = new THREE.DataTexture(
    this.motion.hits.bytes,
    WAVEFORM_SAMPLES,
    KICK_SLOTS,
    THREE.RedFormat,
  );
  private readonly fog: THREE.WebGLRenderTarget;
  private readonly fogMaterial: THREE.ShaderMaterial;
  private readonly own = {
    uNoise: { value: null as THREE.Texture | null },
    uWaves: { value: this.waves },
    uRings: { value: this.motion.rings },
    uShards: { value: this.motion.shards },
    uGlints: { value: this.motion.glints },
    uPulse: { value: this.motion.kick },
    uEnergy: { value: 0 },
    uQuake: { value: 0 },
    uDrop: { value: this.motion.drop },
    uSpinAxis: { value: this.motion.spinAxis },
    uMagneticAxis: { value: this.motion.magneticAxis },
    uFacing: { value: this.motion.facing },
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
    renderer: THREE.WebGLRenderer,
    private readonly stage: HdrStage,
    shared: Record<string, THREE.IUniform>,
  ) {
    this.waves.minFilter = this.waves.magFilter = THREE.LinearFilter;
    this.waves.needsUpdate = true;
    this.own.uNoise.value = stage.noise;
    this.fog = hdrTarget(renderer);
    const uniforms = { ...shared, ...this.own };
    this.fogMaterial = stage.material(pulsarFogFragment, uniforms);
    this.world.add(
      stage.quad(
        stage.material(pulsarStarFragment, {
          ...uniforms,
          uFog: { value: this.fog.texture },
        }),
      ),
    );
    const layer = ({ count, vertexShader }: (typeof LAYERS)["field"]) => {
      const points = stage.particles(count, vertexShader, uniforms);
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
    this.mesh = stage.quad(
      stage.material(pulsarGradeFragment, {
        ...uniforms,
        uPicture: { value: stage.picture.texture },
        uBloom: { value: stage.bloom },
      }),
    );
  }

  precompile(): void {
    this.stage.precompile(this.world, [this.fogMaterial]);
  }

  resize(width: number, height: number): void {
    const scale = Math.min(1, FOG_SIDE / Math.min(width, height));
    this.fog.setSize(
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
    own.uEnergy.value = motion.energy;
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
    this.stage.run(this.fogMaterial, this.fog);
    this.stage.render(this.world);
  }

  dispose(): void {
    this.mesh.removeFromParent();
    (this.mesh.material as THREE.ShaderMaterial).dispose();
    disposeWorld(this.world, this.stage);
    this.fogMaterial.dispose();
    this.fog.dispose();
    this.waves.dispose();
  }
}
