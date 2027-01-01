//! Moves the Kaleidoscope: a relief of metal blocks laid out by folding
//! mirrors, with light burning underneath. Each musical event drives its own
//! part of it.
//!
//! | Music          | Kaleidoscope                                             |
//! | -------------- | -------------------------------------------------------- |
//! | Kick           | A ring of blocks is thrown up and travels outward        |
//! | Bass           | The light under the blocks swells through the seams,     |
//! |                | wide for low notes and tight for high ones               |
//! | Mids           | Some of the blocks glow from within, like lanterns       |
//! | Vocals         | The heart in the middle warms                            |
//! | Snare or clap  | The spokes light up block by block, outward              |
//! | Hats           | Single blocks glint on the outer rings                   |
//! | Highs          | The blocks' edges catch a fine light                     |
//! | Downbeat       | The mirrors turn one step, and the pattern refolds       |
//! | Build          | The relief sinks, the light drains inward, a spire rises |
//! | Drop           | The spire falls and a wave throws everything up          |
//!
//! Everything that depends only on the distance from the middle is worked out
//! here, into `rings`, so the shader reads one table however many kicks are
//! on their way out.

// Table indices are small and the shaders read f32, so these casts cannot
// lose anything that matters.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::f32::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, FRAC_PI_6, FRAC_PI_8, TAU};

use super::LOOKS;
use crate::events::MusicEvents;
use crate::gpu::{Vec2, Vec3, Vec4};
use crate::hits::{Hits, Random, SPENT};
use crate::levels::{Levels, ease, envelope, smoothstep};

pub const KICKS: usize = 6;
pub const SNARES: usize = 3;
pub const HATS: usize = 4;
/// Mirrors the plane is folded by after the ones that make the sectors.
pub const FOLDS: usize = 4;
/// Entries of the radial table, and the distance the last one stands for, in
/// half screen heights.
pub const RINGS: usize = 128;
pub const REACH: f32 = 2.4;

/// How far a ray may travel sideways before it has to look at `tops` again.
pub const STRIDE: f32 = 0.15;
/// That, and half the diagonal of the largest block, whose height is that of
/// its middle.
const CLEARANCE: f32 = STRIDE + 0.13;

/// Kicks start this far out and travel this far per second.
const WAVE_START: f32 = 0.06;
const WAVE_SPEED: f32 = 1.35;
/// A kick's wave is gone by the time it gets this far.
const WAVE_END: f32 = 1.05;
const DROP_SPEED: f32 = 1.15;
/// Seconds a change of look takes.
pub const MORPH_SECONDS: f32 = 3.0;
/// Seconds a step of the mirrors takes to cover 63% of the way.
const STEP_SECONDS: f32 = 0.16;
/// Without a bar grid, the mirrors step on a kick at least this far apart.
const UNGRIDDED_STEP: f32 = 1.9;

type Rgb = [f32; 3];

/// The shape and colors of one look.
#[derive(Debug, Clone, Copy)]
struct Look {
    /// Angles of the two mirrors that cut the quarter plane into sectors. A
    /// quarter turn leaves the quarter as it is.
    mirrors: [f32; 2],
    /// Turn between one inner fold and the next.
    turn: f32,
    /// How far apart the inner mirrors stand.
    spread: f32,
    /// Size of a block with its share of the seam, in half screen heights.
    cell: [f32; 2],
    /// How far every other row is shifted, in blocks.
    bond: f32,
    /// Width of the seams.
    seam: f32,
    /// How much the heights of neighboring blocks differ.
    jitter: f32,
    /// How much of each relief: a dome, a crater's rim, terraces, and towers.
    relief: [f32; 4],
    /// The light under the blocks, the accent, and the metal, in linear light.
    light: Rgb,
    accent: Rgb,
    metal: Rgb,
}

/// Citadel, snowflake, amphitheater, and towers.
const KALEIDOSCOPE_LOOKS: [Look; LOOKS] = [
    Look {
        mirrors: [FRAC_PI_4, FRAC_PI_2],
        turn: FRAC_PI_4,
        spread: 1.0,
        cell: [0.16, 0.08],
        bond: 0.5,
        seam: 0.007,
        jitter: 0.14,
        relief: [1.0, 0.0, 0.0, 0.0],
        light: [1.0, 0.34, 0.06],
        accent: [0.35, 0.75, 1.0],
        metal: [0.62, 0.5, 0.46],
    },
    Look {
        mirrors: [FRAC_PI_3, FRAC_PI_6],
        turn: FRAC_PI_3,
        spread: 0.8,
        cell: [0.21, 0.055],
        bond: 0.5,
        seam: 0.006,
        jitter: 0.1,
        relief: [0.0, 1.0, 0.0, 0.0],
        light: [0.07, 0.42, 1.0],
        accent: [1.0, 0.5, 0.72],
        metal: [0.42, 0.52, 0.68],
    },
    Look {
        mirrors: [FRAC_PI_4, FRAC_PI_8],
        turn: FRAC_PI_4,
        spread: 0.65,
        cell: [0.095, 0.095],
        bond: 0.0,
        seam: 0.006,
        jitter: 0.07,
        relief: [0.0, 0.0, 1.0, 0.0],
        light: [0.52, 0.14, 1.0],
        accent: [1.0, 0.72, 0.25],
        metal: [0.52, 0.46, 0.64],
    },
    Look {
        mirrors: [FRAC_PI_4, FRAC_PI_2],
        turn: FRAC_PI_6,
        spread: 1.25,
        cell: [0.135, 0.135],
        bond: 0.0,
        seam: 0.009,
        jitter: 0.3,
        relief: [0.0, 0.0, 0.0, 1.0],
        light: [0.04, 0.8, 0.42],
        accent: [1.0, 0.5, 0.3],
        metal: [0.45, 0.58, 0.54],
    },
];

/// A look's numbers, gliding from one look to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub mirrors: Vec2,
    pub turn: f32,
    pub spread: f32,
    pub cell: Vec2,
    pub bond: f32,
    pub seam: f32,
    pub jitter: f32,
    pub relief: Vec4,
    pub light: Vec3,
    pub accent: Vec3,
    pub metal: Vec3,
}

impl Shape {
    fn of(look: &Look) -> Self {
        Self {
            mirrors: Vec2::from(look.mirrors),
            turn: look.turn,
            spread: look.spread,
            cell: Vec2::from(look.cell),
            bond: look.bond,
            seam: look.seam,
            jitter: look.jitter,
            relief: Vec4::from(look.relief),
            light: Vec3::from(look.light),
            accent: Vec3::from(look.accent),
            metal: Vec3::from(look.metal),
        }
    }

    /// `t` of the way from `a` to `b`. The mirrors swing and the blocks
    /// change size, so the same blocks become the next pattern.
    fn blend(a: &Self, b: &Self, t: f32) -> Self {
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        Self {
            mirrors: a.mirrors.lerp(b.mirrors, t),
            turn: lerp(a.turn, b.turn),
            spread: lerp(a.spread, b.spread),
            cell: a.cell.lerp(b.cell, t),
            bond: lerp(a.bond, b.bond),
            seam: lerp(a.seam, b.seam),
            jitter: lerp(a.jitter, b.jitter),
            relief: a.relief.lerp(b.relief, t),
            light: turn_hue(a.light, b.light, t),
            accent: turn_hue(a.accent, b.accent, t),
            metal: a.metal.lerp(b.metal, t),
        }
    }

    /// The height of the relief `r` from the middle, before the music.
    fn height(&self, r: f32) -> f32 {
        let dome = 0.5 * bell(r, 0.0, 0.52);
        let rim = 0.44 * bell(r, 0.6, 0.2) + 0.1 * bell(r, 0.0, 0.14);
        let terraces =
            (0.14 + 0.24 * (0.5 + 0.5 * (r * 15.0).cos())) * (1.0 - smoothstep(0.55, 1.1, r));
        let towers = 0.3 * (1.0 - smoothstep(0.45, 1.05, r));
        self.relief.dot(Vec4::new(dome, rim, terraces, towers))
    }

    #[cfg(test)]
    fn numbers(&self) -> Vec<f32> {
        [self.light, self.accent, self.metal]
            .iter()
            .flat_map(Vec3::to_array)
            .chain(self.relief.to_array())
            .chain(self.mirrors.to_array())
            .chain(self.cell.to_array())
            .chain([self.turn, self.spread, self.bond, self.seam, self.jitter])
            .collect()
    }
}

/// A color's hue as a share of the color wheel, its saturation, and its
/// brightest channel.
fn wheel(color: Vec3) -> Vec3 {
    let (high, low) = (color.max_element(), color.min_element());
    let spread = (high - low).max(1e-6);
    let sixth = if color.x >= high {
        (color.y - color.z) / spread
    } else if color.y >= high {
        2.0 + (color.z - color.x) / spread
    } else {
        4.0 + (color.x - color.y) / spread
    };
    Vec3::new(
        (sixth / 6.0).rem_euclid(1.0),
        (high - low) / high.max(1e-6),
        high,
    )
}

/// `t` of the way from `a` to `b` the short way round the color wheel, at a
/// steady pace. Mixing the colors instead would pass through grey, since some
/// looks' colors are nearly opposite.
fn turn_hue(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    let (from, to) = (wheel(a), wheel(b));
    let turn = (to.x - from.x + 0.5).rem_euclid(1.0) - 0.5;
    let hue = (from.x + turn * t) * 6.0;
    let mixed = from.lerp(to, t);
    let channel = |at: f32| {
        let x = ((hue + at).rem_euclid(6.0) - 3.0).abs() - 1.0;
        mixed.z * (1.0 + (x.clamp(0.0, 1.0) - 1.0) * mixed.y)
    };
    Vec3::new(channel(0.0), channel(4.0), channel(2.0))
}

/// A bell curve around `middle`, 1 at its top.
fn bell(r: f32, middle: f32, width: f32) -> f32 {
    let x = (r - middle) / width;
    (-x * x).exp()
}

/// Everything the shaders need to know about this moment.
#[derive(Debug, Clone)]
pub struct Motion {
    pub shape: Shape,
    /// Per ring, from the middle out: height of the blocks, how much heights
    /// differ, the light under them, and the accent light of a passing wave.
    pub rings: [Vec4; RINGS],
    /// Per ring, a height that no block within `CLEARANCE` of it reaches.
    pub tops: [f32; RINGS],
    /// Per inner fold: where its mirrors stand.
    pub folds: [Vec2; FOLDS],
    /// Per clap: how far out it is, its strength, and which spokes it runs
    /// along (0 or 1).
    pub claps: [Vec3; SNARES],
    /// Per hat: which blocks glint, and how brightly.
    pub glints: [Vec2; HATS],
    /// How far the camera leans to the side.
    pub eye: Vec2,
    /// Where the key light stands, as an angle.
    pub lamp: f32,
    /// How much of the plane fits on screen: a build draws nearer.
    pub zoom: f32,
    pub swell: f32,
    pub mids: f32,
    pub highs: f32,
    pub vocal: f32,
    pub drain: f32,
    /// Overall light: low in quiet passages and when paused.
    pub glow: f32,
    /// Seconds the scene has run, for the film's grain.
    pub time: f64,
    reach: f32,
    drop_age: f32,
    drop_strength: f32,
    /// Each fold's place on its swing, where it is heading, and how fast.
    swing: [f32; FOLDS],
    swing_to: [f32; FOLDS],
    since_step: f32,
    steps: usize,
    lean: f32,
    look: usize,
    from: Shape,
    to: Shape,
    progress: f32,
    kicks: Hits<KICKS>,
    snares: Hits<SNARES>,
    hats: Hits<HATS>,
    clapped: f32,
    random: Random,
}

impl Default for Motion {
    fn default() -> Self {
        let shape = Shape::of(&KALEIDOSCOPE_LOOKS[0]);
        let swing = [0.4, 2.1, 3.9, 5.2];
        let mut motion = Self {
            shape,
            rings: [Vec4::ZERO; RINGS],
            tops: [0.0; RINGS],
            folds: [Vec2::ZERO; FOLDS],
            claps: [Vec3::ZERO; SNARES],
            glints: [Vec2::ZERO; HATS],
            eye: Vec2::ZERO,
            lamp: 0.8,
            zoom: 1.0,
            swell: 0.0,
            mids: 0.0,
            highs: 0.0,
            vocal: 0.0,
            drain: 0.0,
            glow: 0.3,
            time: 0.0,
            reach: 0.6,
            drop_age: SPENT,
            drop_strength: 0.0,
            swing,
            swing_to: swing,
            since_step: 0.0,
            steps: 0,
            lean: 0.0,
            look: 0,
            from: shape,
            to: shape,
            progress: 1.0,
            kicks: Hits::new(),
            snares: Hits::new(),
            hats: Hits::new(),
            clapped: 0.0,
            random: Random::default(),
        };
        motion.publish();
        motion
    }
}

impl Motion {
    /// Folds into look `index`, or jumps straight to it.
    pub fn set_look(&mut self, index: usize, jump: bool) {
        let next = index % LOOKS;
        let to = Shape::of(&KALEIDOSCOPE_LOOKS[next]);
        if jump {
            self.shape = to;
            self.from = to;
            self.to = to;
            self.progress = 1.0;
            self.publish();
        } else if next != self.look {
            self.from = self.shape;
            self.to = to;
            self.progress = 0.0;
            // Coming back to a look later finds its mirrors elsewhere.
            self.turn_mirrors(1.0);
        }
        self.look = next;
    }

    /// Starts over, without the hits, swells, and waves of the last time it
    /// was shown. The look and the mirrors stay.
    pub fn show(&mut self) {
        self.kicks = Hits::new();
        self.snares = Hits::new();
        self.hats = Hits::new();
        self.drop_age = SPENT;
        self.drop_strength = 0.0;
        self.swell = 0.0;
        self.mids = 0.0;
        self.highs = 0.0;
        self.vocal = 0.0;
        self.drain = 0.0;
        self.zoom = 1.0;
        self.swing = self.swing_to;
        self.progress = 1.0;
        self.shape = self.to;
        self.publish();
    }

    /// Sends two of the mirrors on to their next place, and all of them when
    /// `amount` is above 1, as on a drop.
    fn turn_mirrors(&mut self, amount: f32) {
        self.since_step = 0.0;
        self.steps = self.steps.wrapping_add(1);
        for (i, to) in self.swing_to.iter_mut().enumerate() {
            if amount > 1.0 || (i + self.steps) % FOLDS < 2 {
                *to += (0.55 + self.random.next() * 0.35) * amount;
            }
        }
    }

    pub fn update(&mut self, dt: f32, events: &MusicEvents, levels: &Levels, vocal: f32) {
        self.time += f64::from(dt);
        self.hit(dt, events);

        if self.progress < 1.0 {
            self.progress = (self.progress + dt / MORPH_SECONDS).min(1.0);
            let t = self.progress;
            let eased = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
            self.shape = if self.progress < 1.0 {
                Shape::blend(&self.from, &self.to, eased)
            } else {
                self.to
            };
        }

        self.since_step += dt;
        if events.dropped {
            self.turn_mirrors(1.8);
        } else if events.downbeat
            || (!events.on_grid() && events.kick.hit && self.since_step > UNGRIDDED_STEP)
        {
            self.turn_mirrors(1.0);
        }
        // Between steps the mirrors creep, and hold almost still in a build.
        let creep = dt * (0.02 + events.drive * 0.025) * (1.0 - events.tension * 0.8);
        for (i, (swing, to)) in self.swing.iter_mut().zip(&mut self.swing_to).enumerate() {
            *to += creep * if i % 2 == 0 { 1.0 } else { -0.7 };
            *swing = ease(*swing, *to, STEP_SECONDS, dt);
            if *swing > TAU && *to > TAU {
                *swing -= TAU;
                *to -= TAU;
            }
        }

        self.drop_age = events.drop_age.min(SPENT);
        self.drop_strength = events.drop_strength;

        let bass = levels.bass * (0.3 + events.drive * 0.7);
        let follow = |from: f32, to: f32, rise: f32, fall: f32| {
            ease(from, to, if to > from { rise } else { fall }, dt)
        };
        self.swell = follow(self.swell, bass, 0.04, 0.2);
        self.reach = ease(self.reach, 0.9 - events.bass_pitch * 0.5, 0.15, dt);
        self.mids = follow(self.mids, levels.mids, 0.08, 0.3);
        self.highs = follow(self.highs, levels.highs, 0.05, 0.2);
        self.vocal = follow(self.vocal, vocal, 0.15, 0.5);

        let tension = events.tension;
        self.drain = follow(self.drain, smoothstep(0.1, 0.9, tension), 0.4, 0.09);
        let loud = 0.2 + levels.loudness * 0.45 + events.drive * 0.35;
        self.glow = ease(self.glow, loud, 0.4, dt);
        self.zoom = follow(self.zoom, 1.0 - self.drain * 0.1, 0.25, 0.6);

        // The camera and the lamp glide round at their own pace, whatever
        // the music does.
        self.lean = (self.lean + dt * 0.11).rem_euclid(TAU);
        self.eye = Vec2::new(self.lean.cos(), (self.lean * 2.0).sin() * 0.55) * 0.6;
        self.lamp = (self.lamp + dt * 0.17).rem_euclid(TAU);

        self.publish();
    }

    /// Ages the drum hits and stores new ones.
    fn hit(&mut self, dt: f32, events: &MusicEvents) {
        self.kicks.age(dt);
        self.snares.age(dt);
        self.hats.age(dt);
        if events.kick.hit {
            self.kicks.add(events.kick.strength, 0.0);
        }
        if events.snare.hit {
            // Claps take turns between the two sets of spokes.
            self.clapped = 1.0 - self.clapped;
            self.snares.add(events.snare.strength, self.clapped);
        }
        if events.hat.hit {
            let seed = (self.random.next() * 1_000.0).floor();
            self.hats.add(events.hat.strength, seed);
        }
    }

    /// Works out what the shader reads.
    fn publish(&mut self) {
        // Each mirror stands nearer than the one before.
        let mut near = 1.0;
        for (fold, swing) in self.folds.iter_mut().zip(&self.swing) {
            let place = Vec2::new(0.5 + 0.2 * swing.sin(), 0.28 + 0.2 * swing.cos());
            *fold = place * near * self.shape.spread;
            near *= 0.62;
        }
        for (clap, snare) in self.claps.iter_mut().zip(&self.snares.slots) {
            let strength = snare.strength * envelope(snare.age, 0.05, 0.28);
            *clap = Vec3::new(
                0.08 + snare.age * 2.1,
                if strength > 0.004 { strength } else { 0.0 },
                snare.seed,
            );
        }
        for (glint, hat) in self.glints.iter_mut().zip(&self.hats.slots) {
            let level = hat.strength * envelope(hat.age, 0.03, 0.11);
            *glint = Vec2::new(hat.seed, if level > 0.01 { level } else { 0.0 });
        }

        let waves = self.kicks.slots.map(|kick| {
            let at = WAVE_START + kick.age * WAVE_SPEED;
            let fade = 1.0 - smoothstep(0.55, WAVE_END, at);
            (at, kick.strength * smoothstep(0.0, 0.07, kick.age) * fade)
        });
        let age = self.drop_age;
        let drop = self.drop_strength * smoothstep(0.0, 0.1, age);
        let (shell, crest) = (age * DROP_SPEED, drop * (-age / 0.9).exp());
        let flood = drop * (-age / 1.6).exp();
        let standing = 0.55 + self.glow * 0.45;

        for (i, ring) in self.rings.iter_mut().enumerate() {
            let r = i as f32 / (RINGS - 1) as f32 * REACH;
            let edge = 1.0 - smoothstep(0.75, 1.5, r);
            let sunk = 1.0 - self.drain * (0.5 + 0.35 * smoothstep(0.1, 0.5, r));
            let wave: f32 = waves.iter().map(|(at, s)| s * bell(r, *at, 0.085)).sum();
            let shock = crest * bell(r, shell, 0.2);
            let height = self.shape.height(r) * standing * sunk
                + self.swell * 0.07 * bell(r, 0.0, 0.5)
                + self.drain * 0.34 * bell(r, 0.0, 0.17)
                + wave.min(1.2) * 0.15
                + shock * 0.34;
            let rough = self.shape.jitter * edge * standing * sunk * (1.0 + flood * 0.6);

            // The heart always burns; the bass spreads it out under the
            // blocks, and a build draws it back in.
            let heart = (0.5 + self.vocal * 0.5 + self.drain * 1.3) * bell(r, 0.0, 0.2);
            let bed = 0.3 * bell(r, 0.0, 0.7) + 0.03 * edge;
            let bass = self.swell * 1.15 * bell(r, 0.0, self.reach);
            let drained = 1.0 - self.drain * 0.94 * smoothstep(0.08, 0.45, r);
            let light =
                (heart + bed + bass + flood * 1.3 * bell(r, 0.0, 0.8)) * self.glow * drained;
            *ring = Vec4::new(height, rough, light, wave.min(1.2) * 1.4 + shock * 1.7);
        }

        let window = (CLEARANCE / REACH * (RINGS - 1) as f32).ceil() as usize + 1;
        for (i, top) in self.tops.iter_mut().enumerate() {
            let near = i.saturating_sub(window)..(i + window + 1).min(RINGS);
            *top = self.rings[near]
                .iter()
                .fold(0.012, |top: f32, ring| top.max(ring.x + ring.y));
        }
    }

    /// The most any block can stand out, where the shader starts looking.
    pub fn ceiling(&self) -> f32 {
        let top = self
            .rings
            .iter()
            .fold(0.0_f32, |top, ring| top.max(ring.x + ring.y));
        top + 0.01
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    #[derive(Default)]
    struct Setup {
        motion: Motion,
        events: MusicEvents,
        levels: Levels,
    }

    impl Setup {
        fn step(&mut self, count: usize) {
            for _ in 0..count {
                self.motion.update(DT, &self.events, &self.levels, 0.0);
                self.events.kick.hit = false;
                self.events.snare.hit = false;
                self.events.hat.hit = false;
                self.events.downbeat = false;
                self.events.dropped = false;
                self.events.drop_age += DT;
            }
        }

        fn drop(&mut self) {
            self.events.dropped = true;
            self.events.drop_age = 0.0;
            self.events.drop_strength = 1.0;
        }

        /// The ring at `r` from the middle.
        fn at(&self, r: f32) -> Vec4 {
            self.motion.rings[(r / REACH * (RINGS - 1) as f32).round() as usize]
        }
    }

    #[test]
    fn a_kick_throws_up_one_ring_that_travels_out_and_is_gone_before_the_edge() {
        let mut s = Setup::default();
        s.step(60);
        let still = s.motion.rings;
        s.events.kick.hit = true;
        s.events.kick.strength = 1.0;
        s.step(1);
        // It swells in instead of switching on.
        assert!(s.motion.rings.iter().all(|r| r.w < 0.4));
        let mut last = 0;
        for frames in [6, 10, 10] {
            s.step(frames);
            let crest = (0..RINGS)
                .max_by(|a, b| s.motion.rings[*a].w.total_cmp(&s.motion.rings[*b].w))
                .unwrap();
            assert!(crest > last, "{crest} after {last}");
            assert!(s.motion.rings[crest].x > still[crest].x + 0.05);
            last = crest;
        }
        s.step(60);
        assert!(s.motion.rings.iter().all(|r| r.w < 1e-3));
    }

    #[test]
    fn claps_take_turns_between_the_spokes_and_hats_only_glint() {
        let mut s = Setup::default();
        for _ in 0..2 {
            s.events.snare.hit = true;
            s.events.snare.strength = 1.0;
            s.step(5);
        }
        assert!(s.motion.claps[0].y > 0.5 && s.motion.claps[1].y > 0.5);
        assert_ne!(s.motion.claps[0].z, s.motion.claps[1].z);
        s.events.hat.hit = true;
        s.events.hat.strength = 1.0;
        s.step(3);
        assert!(s.motion.glints[0].y > 0.5);
        assert!(s.motion.rings.iter().all(|r| r.w < 1e-3));
        s.step(180);
        assert!(s.motion.claps.iter().all(|c| c.y == 0.0));
        assert!(s.motion.glints.iter().all(|g| g.y == 0.0));
    }

    #[test]
    fn low_notes_light_the_seams_further_out_than_high_ones() {
        let lit = |pitch: f32, bass: f32| {
            let mut s = Setup::default();
            s.events.drive = 1.0;
            s.events.bass_pitch = pitch;
            s.levels.bass = bass;
            s.step(120);
            s.at(0.7).z
        };
        assert!(lit(0.0, 1.0) > lit(1.0, 1.0) * 1.5);
        assert!(lit(0.5, 1.0) > lit(0.5, 0.0) * 1.3);
    }

    #[test]
    fn the_mirrors_step_on_the_downbeat_and_glide_there() {
        let mut s = Setup::default();
        s.step(60);
        let moved = |s: &mut Setup, frames| {
            let before = s.motion.folds;
            s.step(frames);
            (0..FOLDS)
                .map(|i| s.motion.folds[i].distance(before[i]))
                .fold(0.0, f32::max)
        };
        let creeping = moved(&mut s, 30);
        s.events.downbeat = true;
        let first = moved(&mut s, 1);
        let rest = moved(&mut s, 29);
        assert!(first < 0.02, "jumps {first}");
        assert!(rest > creeping * 4.0, "{rest} against {creeping}");
    }

    #[test]
    fn without_a_grid_the_mirrors_still_step_on_some_kicks() {
        let mut s = Setup::default();
        for _ in 0..8 {
            s.events.kick.hit = true;
            s.events.kick.strength = 1.0;
            s.step(30);
        }
        assert!((1..=2).contains(&s.motion.steps), "{}", s.motion.steps);
    }

    #[test]
    fn a_build_gathers_the_light_into_a_spire_and_the_drop_throws_it_out() {
        let mut s = Setup::default();
        s.events.drive = 1.0;
        s.levels.loudness = 0.7;
        s.step(180);
        let (heart, far) = (s.at(0.0), s.at(0.7));
        s.events.tension = 1.0;
        s.step(180);
        assert!(s.at(0.7).z < far.z * 0.2, "the rim stays lit");
        assert!(s.at(0.7).x < far.x * 0.5, "the relief stays up");
        assert!(s.at(0.0).z > heart.z * 1.3, "the heart does not gather");
        s.events.tension = 0.0;
        s.drop();
        s.step(1);
        assert!(s.motion.rings.iter().all(|r| r.w < 0.2), "switches on");
        s.step(24);
        assert!(s.at(0.5).w > 0.5, "no wave: {}", s.at(0.5).w);
        s.step(40);
        assert!(s.at(0.7).z > far.z, "the light does not come back");
    }

    #[test]
    fn stays_quiet_in_quiet_passages_and_never_pumps_on_the_beat() {
        let mut loud = Setup::default();
        loud.events.drive = 1.0;
        loud.levels.loudness = 0.9;
        loud.step(240);
        let mut quiet = Setup::default();
        quiet.step(240);
        assert!(quiet.motion.glow < loud.motion.glow * 0.4);
        let glow = loud.motion.glow;
        for _ in 0..4 {
            loud.events.kick.hit = true;
            loud.events.kick.strength = 1.0;
            loud.step(30);
            assert!((loud.motion.glow - glow).abs() < 0.01);
        }
    }

    #[test]
    fn each_look_folds_into_the_next_without_a_step() {
        let mut s = Setup::default();
        for next in 1..=LOOKS {
            s.motion.set_look(next % LOOKS, false);
            let mut previous = s.motion.shape.numbers();
            for _ in 0..(MORPH_SECONDS / DT) as usize + 2 {
                s.step(1);
                let now = s.motion.shape.numbers();
                for (a, b) in now.iter().zip(&previous) {
                    assert!((a - b).abs() < 0.06, "{a} after {b}");
                }
                previous = now;
            }
            assert_eq!(s.motion.shape, Shape::of(&KALEIDOSCOPE_LOOKS[next % LOOKS]));
        }
    }

    #[test]
    fn a_change_of_palette_never_turns_grey() {
        for (i, from) in KALEIDOSCOPE_LOOKS.iter().enumerate() {
            let (a, b) = (
                Vec3::from(from.light),
                Vec3::from(KALEIDOSCOPE_LOOKS[(i + 1) % LOOKS].light),
            );
            assert!(turn_hue(a, b, 0.0).abs_diff_eq(a, 1e-4));
            assert!(turn_hue(a, b, 1.0).abs_diff_eq(b, 1e-4));
            for step in 0..=20 {
                let color = turn_hue(a, b, step as f32 / 20.0);
                assert!(color.max_element() - color.min_element() > 0.6, "{color}");
            }
        }
    }

    #[test]
    fn nothing_in_the_view_twitches_when_everything_hits() {
        let mut s = Setup::default();
        s.step(60);
        s.events.kick.hit = true;
        s.events.kick.strength = 1.0;
        s.events.downbeat = true;
        s.drop();
        for _ in 0..240 {
            let (eye, zoom) = (s.motion.eye, s.motion.zoom);
            s.step(1);
            assert!(s.motion.eye.distance(eye) < 0.005);
            assert!((s.motion.zoom - zoom).abs() < 0.005);
        }
    }

    #[test]
    fn starts_over_each_time_it_is_shown_keeping_its_look() {
        let mut s = Setup::default();
        s.events.kick.hit = true;
        s.events.kick.strength = 1.0;
        s.levels.bass = 1.0;
        s.events.tension = 1.0;
        s.drop();
        s.step(20);
        s.motion.set_look(2, false);
        s.step(5);
        s.motion.show();
        assert_eq!((s.motion.swell, s.motion.drain), (0.0, 0.0));
        assert!(s.motion.rings.iter().all(|r| r.w == 0.0));
        assert_eq!(s.motion.shape, Shape::of(&KALEIDOSCOPE_LOOKS[2]));
    }

    #[test]
    fn no_block_reaches_above_the_height_its_rays_skip_to() {
        let widest = KALEIDOSCOPE_LOOKS
            .iter()
            .map(|look| Vec2::from(look.cell).length() * 0.5)
            .fold(0.0, f32::max);
        assert!(CLEARANCE - STRIDE > widest, "a block is {widest} across");
        let mut s = Setup::default();
        s.drop();
        s.step(30);
        for i in 0..RINGS {
            for j in 0..RINGS {
                if i.abs_diff(j) as f32 * REACH / (RINGS - 1) as f32 <= CLEARANCE {
                    let ring = s.motion.rings[j];
                    assert!(s.motion.tops[i] >= ring.x + ring.y);
                }
            }
        }
    }

    #[test]
    fn hours_of_play_keep_every_number_small() {
        let mut s = Setup::default();
        for _ in 0..300 {
            s.events.downbeat = true;
            s.step(30);
        }
        assert!(s.motion.swing.iter().all(|v| v.abs() < 20.0));
        assert!(s.motion.folds.iter().all(|f| f.is_finite()));
        assert!(s.motion.ceiling() < 1.2);
    }
}
