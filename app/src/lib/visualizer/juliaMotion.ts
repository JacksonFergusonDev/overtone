/**
 * Moves the Julia scene: a Julia set drawn as one thread of light around a
 * dark body, with glowing gas in its folds. Each musical event drives its own
 * part of it.
 *
 * | Music          | Julia                                                 |
 * | -------------- | ------------------------------------------------------- |
 * | Kick           | A wave from each chamber's heart out into its folds     |
 * | Bass           | The thread thickens and its corona ripples at its pitch |
 * | Snare or clap  | A flare bursts off one spot on the thread               |
 * | Hats           | Glints along the thread                                 |
 * | Downbeat       | A ring of light closes in on the thread from outside    |
 * | Build          | The folds retract, and light drains into the hearts     |
 * | Drop           | The folds burst back open and throw off a shell         |
 *
 * The set is z -> z^2 + c with c inside the Mandelbrot set's main cardioid,
 * so its Julia set is always one closed curve. A look is a point on that
 * cardioid; moving c along it bends the same curve into the next shape.
 */
import * as THREE from "three";
import { HitHistory, KICK_SLOTS, SNARE_SLOTS, SPENT } from "./hitHistory";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";

const TAU = Math.PI * 2;

export interface JuliaLook {
  /**
   * Angle of the multiplier at the attracting fixed point, in turns. Near
   * p/q the curve grows q arms that spiral into its heart.
   */
  turn: number;
  /** Size of that multiplier, below 1. Nearer 1 cuts deeper folds. */
  radius: number;
  /** Julia units across the short side of the screen. */
  span: number;
  /** Deep, hot, and pale tones, in linear light. */
  palette: readonly [Rgb, Rgb, Rgb];
}

type Rgb = readonly [number, number, number];

/**
 * Spiral scrolls in ice, a chain of bubbles in embers, a jagged dragon in
 * violet, and a four-leafed clover in rose. In this order they take one turn
 * around the cardioid, so each glides into the next through the shapes
 * between them.
 */
export const JULIA_LOOKS: readonly JuliaLook[] = [
  {
    turn: 0.15,
    radius: 0.972,
    span: 3.2,
    palette: [
      [0.05, 0.22, 1.0],
      [0.3, 0.66, 1.0],
      [0.84, 0.94, 1.0],
    ],
  },
  {
    turn: 1 / 3,
    radius: 0.972,
    span: 3.4,
    palette: [
      [0.95, 0.2, 0.04],
      [1.0, 0.52, 0.16],
      [1.0, 0.87, 0.68],
    ],
  },
  {
    turn: 0.45,
    radius: 0.97,
    span: 3.7,
    palette: [
      [0.32, 0.1, 1.0],
      [0.66, 0.42, 1.0],
      [0.93, 0.88, 1.0],
    ],
  },
  {
    turn: 1.02,
    radius: 0.972,
    span: 2.95,
    palette: [
      [0.85, 0.08, 0.3],
      [1.0, 0.42, 0.55],
      [1.0, 0.86, 0.88],
    ],
  },
];

/** The fixed point's multiplier never reaches 1, where the curve would pinch. */
export const MAX_RADIUS = 0.985;
/** How far a build pulls the multiplier in, smoothing the folds away. */
const GATHER_RADIUS = 0.13;
/** Kick waves start this deep in the hearts and cross the gas this fast. */
export const WAVE_START = -1.4;
const WAVE_SPEED = 4.2;

export interface Complex {
  x: number;
  y: number;
}

/** The Julia parameter for a multiplier: c = mu/2 - mu^2/4. */
export function juliaParameter(
  turn: number,
  radius: number,
): {
  c: Complex;
  mu: Complex;
} {
  const mu = {
    x: radius * Math.cos(turn * TAU),
    y: radius * Math.sin(turn * TAU),
  };
  return {
    mu,
    c: {
      x: mu.x / 2 - (mu.x * mu.x - mu.y * mu.y) / 4,
      y: mu.y / 2 - (mu.x * mu.y) / 2,
    },
  };
}

/** Whether z leaves for infinity under z -> z^2 + c. */
export function escapes(z: Complex, c: Complex, steps = 400): boolean {
  let { x, y } = z;
  for (let i = 0; i < steps; i += 1) {
    if (x * x + y * y > 16) return true;
    const nx = x * x - y * y + c.x;
    y = 2 * x * y + c.y;
    x = nx;
  }
  return false;
}

/**
 * A point on the thread: the first place a line from the heart in the given
 * direction leaves the dark body, found by halving the interval.
 */
export function threadPoint(angle: number, c: Complex, mu: Complex): Complex {
  const heart = { x: mu.x / 2, y: mu.y / 2 };
  const at = (t: number) => ({
    x: heart.x + Math.cos(angle) * t,
    y: heart.y + Math.sin(angle) * t,
  });
  // March out until the line first leaves, then narrow it down.
  let inside = 0;
  let outside = 0.02;
  while (outside < 3 && !escapes(at(outside), c)) {
    inside = outside;
    outside += 0.02;
  }
  for (let i = 0; i < 24; i += 1) {
    const mid = (inside + outside) / 2;
    if (escapes(at(mid), c)) outside = mid;
    else inside = mid;
  }
  return at((inside + outside) / 2);
}

/** Terms of Koenigs' series after the first, and how far out it is trusted. */
export const SERIES_TERMS = 7;
export const SERIES_REACH = 0.25;

/**
 * Koenigs' map at the heart as a power series in w = z - heart: the
 * coordinates in which one step of the orbit is just a multiplication by mu.
 * With f(w) = mu w + w^2, phi(f(w)) = mu phi(w) fixes each term in turn.
 * Returns pairs (re, im) of the terms for w^2 up to w^(SERIES_TERMS + 1).
 */
export function koenigsSeries(
  mu: Complex,
  out = new Float32Array(SERIES_TERMS * 2),
): Float32Array {
  const order = SERIES_TERMS + 1;
  const mul = (a: Complex, b: Complex): Complex => ({
    x: a.x * b.x - a.y * b.y,
    y: a.x * b.y + a.y * b.x,
  });
  // powers[k][m]: the w^m term of f(w)^k.
  const f: Complex[] = Array.from({ length: order + 1 }, () => ({
    x: 0,
    y: 0,
  }));
  f[1] = { ...mu };
  f[2] = { x: 1, y: 0 };
  const powers: Complex[][] = [f.map(() => ({ x: 0, y: 0 })), f];
  for (let k = 2; k <= order; k += 1) {
    const next = f.map(() => ({ x: 0, y: 0 }));
    for (let i = 0; i <= order; i += 1) {
      for (let j = 1; i + j <= order && j <= 2; j += 1) {
        const term = mul(powers[k - 1][i], f[j]);
        next[i + j].x += term.x;
        next[i + j].y += term.y;
      }
    }
    powers.push(next);
  }
  const a: Complex[] = [
    { x: 0, y: 0 },
    { x: 1, y: 0 },
  ];
  let muPower = { ...mu };
  for (let m = 2; m <= order; m += 1) {
    muPower = mul(muPower, mu);
    let sum = { x: 0, y: 0 };
    for (let k = 1; k < m; k += 1) {
      const term = mul(a[k], powers[k][m]);
      sum = { x: sum.x + term.x, y: sum.y + term.y };
    }
    // a_m (mu - mu^m) = sum
    const den = { x: mu.x - muPower.x, y: mu.y - muPower.y };
    const norm = den.x * den.x + den.y * den.y;
    a.push({
      x: (sum.x * den.x + sum.y * den.y) / norm,
      y: (sum.y * den.x - sum.x * den.y) / norm,
    });
    out[(m - 2) * 2] = a[m].x;
    out[(m - 2) * 2 + 1] = a[m].y;
  }
  return out;
}

/**
 * How deep z lies in the body: log |phi(z)|, from minus infinity at the heart
 * up toward the thread. Returns null when z escapes or never settles.
 */
export function depth(
  z: Complex,
  c: Complex,
  mu: Complex,
  series: Float32Array,
  steps = 400,
): number | null {
  const heart = { x: mu.x / 2, y: mu.y / 2 };
  const k = -Math.log(Math.hypot(mu.x, mu.y));
  let { x, y } = z;
  for (let n = 0; n < steps; n += 1) {
    if (x * x + y * y > 4096) return null;
    const w = { x: x - heart.x, y: y - heart.y };
    if (w.x * w.x + w.y * w.y < SERIES_REACH * SERIES_REACH) {
      // Horner's rule over the series, then w + w^2 * sum.
      let sum = {
        x: series[(SERIES_TERMS - 1) * 2],
        y: series[(SERIES_TERMS - 1) * 2 + 1],
      };
      for (let i = SERIES_TERMS - 2; i >= 0; i -= 1) {
        sum = {
          x: sum.x * w.x - sum.y * w.y + series[i * 2],
          y: sum.x * w.y + sum.y * w.x + series[i * 2 + 1],
        };
      }
      const w2 = { x: w.x * w.x - w.y * w.y, y: 2 * w.x * w.y };
      const g = {
        x: w.x + sum.x * w2.x - sum.y * w2.y,
        y: w.y + sum.x * w2.y + sum.y * w2.x,
      };
      return n * k + Math.log(Math.hypot(g.x, g.y));
    }
    const nx = x * x - y * y + c.x;
    y = 2 * x * y + c.y;
    x = nx;
  }
  return null;
}

interface Shape {
  turn: number;
  radius: number;
  span: number;
}

/**
 * Where to aim for the next look: always forward around the cardioid, so a
 * full round of looks is one turn, but never the long way round for a small
 * step back.
 */
function forwardTurn(from: number, to: number): number {
  const delta = (((to - from) % 1) + 1) % 1;
  return from + (delta > 0.75 ? delta - 1 : delta);
}

function smootherstep(t: number): number {
  const x = Math.min(1, Math.max(0, t));
  return x * x * x * (x * (x * 6 - 15) + 10);
}

export class JuliaMotion {
  readonly hits: HitHistory;
  /** The Julia parameter and the multiplier at its attracting fixed point. */
  readonly c = new THREE.Vector2();
  readonly mu = new THREE.Vector2();
  /** Koenigs' series at the heart, as (re, im) pairs; see `koenigsSeries`. */
  readonly series = Array.from(
    { length: SERIES_TERMS },
    () => new THREE.Vector2(),
  );
  private readonly terms = new Float32Array(SERIES_TERMS * 2);
  /**
   * Depth of the critical point, the body's widest place. Depths are
   * measured from it, since near-parabolic shapes run deep everywhere.
   */
  middle = 0;
  /** Deep, hot, and pale tones of the current look, in linear light. */
  readonly deep = new THREE.Vector3();
  readonly hot = new THREE.Vector3();
  readonly pale = new THREE.Vector3();
  /** Per kick: wave front (in the gas's depth), brightness, youth, and row. */
  readonly waves = Array.from(
    { length: KICK_SLOTS },
    () => new THREE.Vector4(),
  );
  /** Per snare: the spot on the thread, age, and brightness. */
  readonly flares = Array.from(
    { length: SNARE_SLOTS },
    () => new THREE.Vector4(),
  );
  /** Age, strength, and seed of the last drop. */
  readonly drop = new THREE.Vector3(SPENT, 0, 0);
  /** The downbeat ring: age and strength. */
  readonly ring = new THREE.Vector2(SPENT, 0);
  /** Julia units across the short side; smaller is closer. */
  span = JULIA_LOOKS[0].span;
  /** The picture's rotation in radians; only ever glides. */
  rotation = 0;
  /** How far the grid in the gas has turned around the hearts. */
  spin = 0;
  zoom = 1;
  swell = 0;
  bassPhase = 0;
  /** 1 when a build has drawn the light into the hearts. */
  drain = 0;
  /** Overall light: low in quiet passages and when paused. */
  glow = 0.3;
  /** The look being shown, or being moved toward. */
  look = 0;
  private readonly from: Shape = { turn: 0, radius: 0, span: 1 };
  private readonly to: Shape = { turn: 0, radius: 0, span: 1 };
  private readonly shape: Shape = { turn: 0, radius: 0, span: 1 };
  private readonly fromColors = [
    new THREE.Vector3(),
    new THREE.Vector3(),
    new THREE.Vector3(),
  ];
  private readonly tone = new THREE.Vector3();
  private progress = 1;
  private seconds = 1;
  private readonly offset: Shape = { turn: 0, radius: 0, span: 1 };
  private direction = 1;
  private readonly spots = Array.from({ length: SNARE_SLOTS }, () => ({
    x: 0,
    y: 0,
  }));

  constructor(private readonly random: () => number = Math.random) {
    this.hits = new HitHistory(random);
    this.settle();
  }

  reset(): void {
    this.hits.reset();
    this.drop.set(SPENT, 0, 0);
    this.ring.set(SPENT, 0);
    this.swell = 0;
    this.drain = 0;
    this.zoom = 1;
    this.settle();
  }

  /** Shows the current look at once, with nothing left to glide. */
  private settle(): void {
    const shape = this.target(this.look);
    Object.assign(this.shape, shape);
    Object.assign(this.from, shape);
    Object.assign(this.to, shape);
    this.fromColors.forEach((tone, i) =>
      tone.fromArray(JULIA_LOOKS[this.look].palette[i]),
    );
    this.progress = 1;
    this.paint(1);
    this.apply();
  }

  /** Picks a new variation of the current look: its arms, depth, and framing. */
  reseed(): void {
    const spread = (size: number) => (this.random() * 2 - 1) * size;
    // The arms change quickly with the angle, so it moves only a little.
    this.offset.turn = spread(0.0025);
    this.offset.radius = spread(0.004);
    this.offset.span = 1 + spread(0.06);
    this.direction = this.random() < 0.5 ? -1 : 1;
    this.glide(this.look);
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

    const next =
      ((Math.round(look) % JULIA_LOOKS.length) + JULIA_LOOKS.length) %
      JULIA_LOOKS.length;
    if (next !== this.look) {
      this.look = next;
      this.glide(next);
    }

    if (events.drop > 0) {
      this.drop.z = this.random() * 100;
      this.reseed();
    }
    this.drop.x = Math.min(60, events.dropAge);
    this.drop.y = events.dropStrength;

    const bass = levels.bass * (0.3 + events.drive * 0.7);
    this.swell = ease(this.swell, bass, bass > this.swell ? 0.03 : 0.18);
    this.bassPhase =
      (this.bassPhase + dt * TAU * (1.2 + events.bassPitch * 2.6)) % TAU;

    this.ring.x = Math.min(SPENT, this.ring.x + dt);
    if (events.downbeat) {
      this.ring.set(0, 0.45 + events.drive * 0.55);
    }
    this.ring.y *= Math.exp(-dt / 0.7);

    const { tension } = events;
    const drained = THREE.MathUtils.smoothstep(tension, 0.15, 0.95);
    this.drain = ease(this.drain, drained, drained > this.drain ? 0.35 : 0.06);
    const loud = 0.25 + levels.loudness * 0.4 + events.drive * 0.35;
    this.glow = ease(this.glow, loud, 0.4);

    this.rotation += dt * this.direction * (0.03 + tension * 0.07);
    this.spin = (this.spin + dt * (0.12 + tension * 1.4)) % TAU;
    const recoil =
      this.drop.y *
      Math.exp(-this.drop.x / 1.6) *
      (1 - Math.exp(-this.drop.x / 0.12));
    const zoom = 1 + tension * 0.16 - recoil * 0.1;
    this.zoom = ease(this.zoom, zoom, events.dropAge < 1 ? 0.16 : 0.5);

    if (this.progress < 1) {
      this.progress = Math.min(1, this.progress + dt / this.seconds);
      this.paint(smootherstep(this.progress));
    }
    this.apply();

    if (events.snareHit) {
      const slot = this.hits.snares.findIndex(({ x: age }) => age === 0);
      const spot = threadPoint(
        this.random() * TAU,
        { x: this.c.x, y: this.c.y },
        { x: this.mu.x, y: this.mu.y },
      );
      Object.assign(this.spots[slot], spot);
    }
    this.publish();
    return stored;
  }

  private target(look: number): Shape {
    const base = JULIA_LOOKS[look];
    return {
      turn: base.turn + this.offset.turn,
      radius: base.radius + this.offset.radius,
      span: base.span * this.offset.span,
    };
  }

  /** Starts bending the current curve into the given look. */
  private glide(look: number): void {
    Object.assign(this.from, this.shape);
    this.fromColors[0].copy(this.deep);
    this.fromColors[1].copy(this.hot);
    this.fromColors[2].copy(this.pale);
    const to = this.target(look);
    to.turn = forwardTurn(this.from.turn, to.turn);
    Object.assign(this.to, to);
    // Longer trips pass more shapes on the way, so they take longer.
    this.seconds = 2.5 + Math.abs(to.turn - this.from.turn) * 9;
    this.progress = 0;
  }

  /** Moves the shape and colors part of the way from one look to the next. */
  private paint(eased: number): void {
    const { from, to, shape } = this;
    const { lerp } = THREE.MathUtils;
    shape.turn = lerp(from.turn, to.turn, eased);
    // On the way, the folds ease out a little so the curve stays legible
    // while it passes through shapes with many fine arms.
    const travel = Math.min(1, Math.abs(to.turn - from.turn) * 6);
    shape.radius =
      lerp(from.radius, to.radius, eased) -
      0.04 * travel * Math.sin(Math.PI * eased);
    shape.span = lerp(from.span, to.span, eased);
    const colors = JULIA_LOOKS[this.look].palette;
    [this.deep, this.hot, this.pale].forEach((tone, i) => {
      tone.copy(this.fromColors[i]).lerp(this.tone.fromArray(colors[i]), eased);
    });
  }

  /** Works out c from the shape, with what the build and the bass do to it. */
  private apply(): void {
    const radius = THREE.MathUtils.clamp(
      this.shape.radius - this.drain * GATHER_RADIUS + this.swell * 0.006,
      0.7,
      MAX_RADIUS,
    );
    const { c, mu } = juliaParameter(this.shape.turn, radius);
    this.c.set(c.x, c.y);
    this.mu.set(mu.x, mu.y);
    koenigsSeries(mu, this.terms);
    this.middle = depth({ x: 0, y: 0 }, c, mu, this.terms) ?? this.middle;
    this.series.forEach((term, i) =>
      term.set(this.terms[i * 2], this.terms[i * 2 + 1]),
    );
    this.span = this.shape.span;
  }

  private publish(): void {
    this.hits.kicks.forEach(({ x: age, y: strength, z: row }, i) => {
      const fade = 1 - THREE.MathUtils.smoothstep(age, 1.1, 1.5);
      this.waves[i].set(
        // One speed for every wave, so none ever catches another.
        WAVE_START + age * WAVE_SPEED,
        strength * Math.exp(-age * 3.2) * fade,
        Math.exp(-age * 5),
        row,
      );
    });
    this.hits.snares.forEach(({ x: age, y: strength }, i) => {
      const spot = this.spots[i];
      this.flares[i].set(
        spot.x,
        spot.y,
        age,
        age > 1.4 ? 0 : strength * Math.exp(-age * 2.8),
      );
    });
  }
}
