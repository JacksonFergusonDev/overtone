import type * as THREE from "three";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { AudioLevels } from "./loudness";

export interface SceneContext {
  scene: THREE.Scene;
  camera: THREE.PerspectiveCamera;
  spectrumTexture: THREE.DataTexture;
  primaryColor: THREE.Color;
  secondaryColor: THREE.Color;
  accentColor: THREE.Color;
  /** Normalized levels, updated by the engine before scenes each frame. */
  levels: Readonly<AudioLevels>;
  /** Live uniform objects shared with screen-space materials. */
  audioUniforms: Readonly<
    Record<
      | "uKick"
      | "uHiHat"
      | "uKickAge"
      | "uKickStrength"
      | "uBrightness"
      | "uBeat"
      | "uHighs"
      | "uMids"
      | "uLoudness"
      | "uVocal"
      | "uDrums"
      | "uAnticipation"
      | "uRelease",
      THREE.IUniform<number>
    >
  >;
  /** Crossfade weights of the active scene's three looks. */
  variants: THREE.Vector3;
}

export interface VisualizerSceneModule {
  readonly group: THREE.Group;
  update(
    dt: number,
    elapsed: number,
    intensity: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
    ctx: SceneContext,
  ): void;
  resize?(width: number, height: number): void;
  dispose(): void;
}
