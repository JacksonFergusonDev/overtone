/**
 * Moves the Fractal scene, Kishimisu's folding rings: each musical event
 * drives its own part of the pattern instead of one level pumping all of it.
 *
 * | Music          | Fractal                                                  |
 * | -------------- | -------------------------------------------------------- |
 * | Kick           | A ripple runs out through the rings from the center      |
 * | Bass           | The pattern swells and its inner rings thicken           |
 * | Snare or clap  | A flare runs outward along one sector                    |
 * | Hats           | Glints on the outer rings only                           |
 * | Downbeat       | A ring of light closes in from the edge                  |
 * | Build          | The rings tighten, slow, and the edges go dark           |
 * | Drop           | The flow is released and a shell of light flies out     |
 *
 * Looks are sets of shape parameters. Changing look moves every parameter
 * from one set to the next, so the same rings fold into the new shape.
 */
import * as THREE from "three";
import { HitHistory, KICK_SLOTS, SNARE_SLOTS, SPENT } from "./hitHistory";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";

const TAU = Math.PI * 2;

type Rgb = readonly [number, number, number];

/** One of Kishimisu's folds, as the parameters the shader blends. */
export interface FractalLook {
  /** Weights of the distance shapes: circle, hexagon, and diamond. */
  round: Rgb;
  /** Weights of the outlined rounded square, outlined triangle, and cross. */
  angular: Rgb;
  /** Rotation per layer: a fixed angle, an angle per layer, and how much it alternates. */
  turn: Rgb;
  /** How many cells each layer folds into. */
  tiling: number;
  /** How quickly rings fade away from the center. */
  falloff: number;
  /** How much of the six-fold mirror and of the log-polar spiral apply. */
  fold: number;
  spiral: number;
  /** Rings per unit of distance. */
  frequency: number;
  /** The look's color and its accent, in linear light. */
  base: Rgb;
  accent: Rgb;
}

const PALETTES = {
  lavender: [0.5, 0.42, 1.0],
  sky: [0.3, 0.72, 1.0],
  mint: [0.3, 0.92, 0.7],
  gold: [1.0, 0.76, 0.3],
  coral: [1.0, 0.45, 0.36],
  rose: [1.0, 0.38, 0.72],
} as const satisfies Record<string, Rgb>;

/**
 * Rings, honeycomb, diamonds, rose mandala, spiral, portal, prisms, and star,
 * each in one color with one accent. The colors walk around the color wheel
 * in order, so each change of look moves to a neighboring hue.
 */
export const FRACTAL_LOOKS: readonly FractalLook[] = [
  look({ round: [1, 0, 0], tiling: 1.5, falloff: 1.0 }, "lavender", "sky"),
  look(
    {
      round: [0, 1, 0],
      turn: [0.2618, 0.2618, 0],
      tiling: 1.48,
      falloff: 0.85,
    },
    "sky",
    "mint",
  ),
  look(
    { round: [0, 0, 1], turn: [0.7854, 0, 0], tiling: 1.52, falloff: 0.9 },
    "mint",
    "gold",
  ),
  look(
    { round: [0.72, 0.28, 0], tiling: 1.45, falloff: 0.78, fold: 1 },
    "gold",
    "coral",
  ),
  look(
    { round: [1, 0, 0], tiling: 1.42, falloff: 0.55, spiral: 1, frequency: 7 },
    "coral",
    "gold",
  ),
  look(
    { angular: [1, 0, 0], turn: [0, 0.35, 1], tiling: 1.5, falloff: 0.85 },
    "rose",
    "coral",
  ),
  look(
    { angular: [0, 1, 0], turn: [0, 1.0472, 0], tiling: 1.46, falloff: 0.82 },
    "lavender",
    "rose",
  ),
  look(
    {
      round: [0.58, 0, 0],
      angular: [0, 0, 0.42],
      turn: [0, 0.3927, 0],
      tiling: 1.54,
      falloff: 0.88,
    },
    "sky",
    "lavender",
  ),
];

function look(
  shape: Partial<Omit<FractalLook, "base" | "accent">>,
  base: keyof typeof PALETTES,
  accent: keyof typeof PALETTES,
): FractalLook {
  return {
    round: [0, 0, 0],
    angular: [0, 0, 0],
    turn: [0, 0, 0],
    tiling: 1.5,
    falloff: 1,
    fold: 0,
    spiral: 0,
    frequency: 8,
    ...shape,
    base: PALETTES[base],
    accent: PALETTES[accent],
  };
}

/** Kick ripples start here and travel this far per second, in screen heights. */
export const RIPPLE_START = 0.04;
const RIPPLE_SPEED = 1.1;
/** A ripple has faded completely by the time it reaches this radius. */
export const RIPPLE_END = 1.15;

function chroma(color: THREE.Color): number {
  return (
    Math.max(color.r, color.g, color.b) - Math.min(color.r, color.g, color.b)
  );
}

/**
 * Keeps a blend of two colors as saturated as its ends, so a change of
 * palette never passes through grey or through the hues between them.
 */
function vivid(
  mixed: THREE.Color,
  a: THREE.Color,
  b: THREE.Color,
  t: number,
): THREE.Color {
  const now = chroma(mixed);
  if (now < 1e-4) return mixed;
  const want = THREE.MathUtils.lerp(chroma(a), chroma(b), t);
  const grey = (mixed.r + mixed.g + mixed.b) / 3;
  const gain = want / now;
  mixed.r = Math.max(0, grey + (mixed.r - grey) * gain);
  mixed.g = Math.max(0, grey + (mixed.g - grey) * gain);
  mixed.b = Math.max(0, grey + (mixed.b - grey) * gain);
  return mixed;
}

/** The parameters the shader reads, gliding from one look to the next. */
export class FractalShape {
  readonly round = new THREE.Vector3();
  readonly angular = new THREE.Vector3();
  readonly turn = new THREE.Vector3();
  readonly base = new THREE.Color();
  readonly accent = new THREE.Color();
  tiling = 1.5;
  falloff = 1;
  fold = 0;
  spiral = 0;
  frequency = 8;

  copy(from: FractalShape): this {
    this.round.copy(from.round);
    this.angular.copy(from.angular);
    this.turn.copy(from.turn);
    this.base.copy(from.base);
    this.accent.copy(from.accent);
    this.tiling = from.tiling;
    this.falloff = from.falloff;
    this.fold = from.fold;
    this.spiral = from.spiral;
    this.frequency = from.frequency;
    return this;
  }

  set(look: FractalLook): this {
    this.round.fromArray(look.round);
    this.angular.fromArray(look.angular);
    this.turn.fromArray(look.turn);
    this.base.fromArray(look.base);
    this.accent.fromArray(look.accent);
    this.tiling = look.tiling;
    this.falloff = look.falloff;
    this.fold = look.fold;
    this.spiral = look.spiral;
    this.frequency = look.frequency;
    return this;
  }

  /** Moves this shape `t` of the way from `a` to `b`. */
  blend(a: FractalShape, b: FractalShape, t: number): this {
    const { lerp } = THREE.MathUtils;
    this.round.lerpVectors(a.round, b.round, t);
    this.angular.lerpVectors(a.angular, b.angular, t);
    this.turn.lerpVectors(a.turn, b.turn, t);
    vivid(this.base.lerpColors(a.base, b.base, t), a.base, b.base, t);
    vivid(this.accent.lerpColors(a.accent, b.accent, t), a.accent, b.accent, t);
    this.tiling = lerp(a.tiling, b.tiling, t);
    this.falloff = lerp(a.falloff, b.falloff, t);
    // Folding changes the whole layout, so it happens in the middle of the
    // morph, while the rest is already moving.
    this.fold = lerp(
      a.fold,
      b.fold,
      THREE.MathUtils.smootherstep(t, 0.25, 0.75),
    );
    this.spiral = lerp(a.spiral, b.spiral, t);
    this.frequency = lerp(a.frequency, b.frequency, t);
    return this;
  }
}

/** Seconds a change of look takes. */
export const MORPH_SECONDS = 3;

function smootherstep(t: number): number {
  const x = Math.min(1, Math.max(0, t));
  return x * x * x * (x * (x * 6 - 15) + 10);
}

export class FractalMotion {
  readonly hits: HitHistory;
  readonly shape = new FractalShape();
  /** Per kick: ripple radius, strength (0 once faded), youth, and row. */
  readonly ripples = Array.from(
    { length: KICK_SLOTS },
    () => new THREE.Vector4(),
  );
  /** Per snare: direction in radians, age, and strength. */
  readonly flares = Array.from(
    { length: SNARE_SLOTS },
    () => new THREE.Vector3(),
  );
  /** The downbeat ring: age and strength. */
  readonly ring = new THREE.Vector2(SPENT, 0);
  /** Age, strength, and seed of the last drop. */
  readonly drop = new THREE.Vector3(SPENT, 0, 0);
  /** How far the rings have flowed outward, in radians of their wave. */
  phase = 0;
  rotation = 0;
  /** Size of the pattern: the bass swells it and a build tightens it. */
  scale = 1;
  swell = 0;
  /** 1 when a build has drained the light from the edges. */
  drain = 0;
  /** Overall light: low in quiet passages and when paused. */
  glow = 0.3;
  /** The look being shown, or being moved toward. */
  look = 0;
  private readonly from = new FractalShape();
  private readonly to = new FractalShape();
  private progress = 1;
  private direction = 1;
  private turnOffset = 0;
  private turnTarget = 0;
  private scaleOffset = 1;
  private scaleTarget = 1;

  constructor(private readonly random: () => number = Math.random) {
    this.hits = new HitHistory(random);
    this.shape.set(FRACTAL_LOOKS[0]);
    this.from.copy(this.shape);
    this.to.copy(this.shape);
  }

  reset(): void {
    this.hits.reset();
    this.ring.set(SPENT, 0);
    this.drop.set(SPENT, 0, 0);
    this.swell = 0;
    this.drain = 0;
    this.scale = this.scaleOffset;
    this.progress = 1;
    this.shape.set(FRACTAL_LOOKS[this.look]);
    this.from.copy(this.shape);
    this.to.copy(this.shape);
    this.publish();
  }

  /** Picks a new variation of the current look: its turn, size, and spin. */
  reseed(): void {
    this.direction = this.random() < 0.5 ? -1 : 1;
    this.turnTarget = (this.random() * 2 - 1) * 0.6;
    this.scaleTarget = 1 + (this.random() * 2 - 1) * 0.08;
  }

  /** Returns true when a kick stored a new waveform. */
  update(
    dt: number,
    events: MusicEvents,
    levels: AudioLevels,
    waveform: Float32Array,
    look: number,
  ): boolean {
    const stored = this.hits.update(dt, events, waveform);
    const ease = (from: number, to: number, seconds: number) =>
      from + (to - from) * (1 - Math.exp(-dt / seconds));

    const count = FRACTAL_LOOKS.length;
    const next = ((Math.round(look) % count) + count) % count;
    if (next !== this.look) {
      this.look = next;
      this.from.copy(this.shape);
      this.to.set(FRACTAL_LOOKS[next]);
      this.progress = 0;
    }
    if (this.progress < 1) {
      this.progress = Math.min(1, this.progress + dt / MORPH_SECONDS);
      this.shape.blend(this.from, this.to, smootherstep(this.progress));
    }

    if (events.drop > 0) {
      this.drop.z = this.random() * 100;
      this.reseed();
    }
    this.drop.x = Math.min(SPENT, events.dropAge);
    this.drop.y = events.dropStrength;
    const release =
      this.drop.y * Math.exp(-this.drop.x / 1.2) * Number(this.drop.x < SPENT);

    const bass = levels.bass * (0.3 + events.drive * 0.7);
    this.swell = ease(this.swell, bass, bass > this.swell ? 0.03 : 0.18);

    this.ring.x = Math.min(SPENT, this.ring.x + dt);
    if (events.downbeat) this.ring.set(0, 0.45 + events.drive * 0.55);
    this.ring.y *= Math.exp(-dt / 0.6);

    const { tension } = events;
    const drained = THREE.MathUtils.smoothstep(tension, 0.15, 0.95);
    this.drain = ease(this.drain, drained, drained > this.drain ? 0.35 : 0.06);
    const loud = 0.25 + levels.loudness * 0.4 + events.drive * 0.35;
    this.glow = ease(this.glow, loud, 0.4);

    // The rings flow with the groove, almost stop in a build, and rush out
    // when the drop releases them.
    const flow =
      (0.35 + events.drive * 0.85) * (1 - tension * 0.8) + release * 3;
    this.phase += dt * flow;
    this.turnOffset = ease(this.turnOffset, this.turnTarget, 1.5);
    this.scaleOffset = ease(this.scaleOffset, this.scaleTarget, 1.5);
    this.rotation +=
      dt * this.direction * (0.035 + events.drive * 0.02) * (1 - tension * 0.6);
    const scale =
      this.scaleOffset *
      (1 + this.swell * 0.06 - tension * 0.2 + release * 0.08);
    this.scale = ease(this.scale, scale, events.dropAge < 1 ? 0.12 : 0.35);

    this.publish();
    return stored;
  }

  /** The rotation of the pattern, with this variation's own offset. */
  get angle(): number {
    return this.rotation + this.turnOffset;
  }

  private publish(): void {
    this.hits.kicks.forEach(({ x: age, y: strength, z: row }, i) => {
      const radius = RIPPLE_START + age * RIPPLE_SPEED;
      const fade = 1 - THREE.MathUtils.smoothstep(radius, 0.7, RIPPLE_END);
      this.ripples[i].set(
        radius,
        strength * Math.exp(-age * 1.6) * fade,
        Math.exp(-age * 4),
        row,
      );
    });
    this.hits.snares.forEach(({ x: age, y: strength, z: seed }, i) => {
      this.flares[i].set(
        (seed / 100) * TAU,
        age,
        age > 1.2 ? 0 : strength * Math.exp(-age * 3),
      );
    });
  }
}
