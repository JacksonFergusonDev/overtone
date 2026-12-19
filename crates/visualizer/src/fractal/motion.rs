//! Moves the Fractal scene, Kishimisu's folding rings: each musical event
//! drives its own part of the pattern instead of one level pumping all of it.
//! A port of the page's former `fractalMotion.ts`.
//!
//! | Music          | Fractal                                                  |
//! | -------------- | -------------------------------------------------------- |
//! | Kick           | A ripple runs out through the rings from the center      |
//! | Bass           | The pattern swells and its inner rings thicken           |
//! | Snare or clap  | A flare runs outward along one sector                    |
//! | Hats           | Glints on the outer rings only                           |
//! | Downbeat       | A ring of light closes in from the edge                  |
//! | Build          | The rings tighten, slow, and the edges go dark           |
//! | Drop           | The flow is released and a shell of light flies out      |
//!
//! Looks are sets of shape parameters. Changing look moves every parameter
//! from one set to the next, so the same rings fold into the new shape.
//!
//! Inspired by the shader art of Kishimisu (<https://www.shadertoy.com/user/kishimisu>),
//! whose folding rings the first look follows. The other seven fold different
//! shapes.

// Sample indices are small and the shaders read f32, so these casts cannot
// lose anything that matters.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use std::f32::consts::{FRAC_PI_3, FRAC_PI_4, FRAC_PI_8, TAU};

use super::LOOKS;
use crate::events::MusicEvents;
use crate::frame::WAVEFORM_SAMPLES;
use crate::gpu::{Vec2, Vec3, Vec4};
use crate::hits::{Hits, Random, SPENT};
use crate::levels::{Levels, ease, smoothstep};

pub const KICKS: usize = 6;
pub const SNARES: usize = 3;
pub const HATS: usize = 4;

/// Kick ripples start here and travel this far per second, in screen heights.
pub const RIPPLE_START: f32 = 0.04;
const RIPPLE_SPEED: f32 = 1.1;
/// A ripple has faded completely by the time it reaches this radius.
pub const RIPPLE_END: f32 = 1.15;
/// Seconds a change of look takes.
pub const MORPH_SECONDS: f32 = 3.0;
/// Seconds the drop's light takes to swell in.
pub const DROP_RISE: f32 = 0.15;
/// The spiral's shift of the rings wraps at this many radians. It is far
/// longer than a session usually lasts, and short enough that the shader's
/// 32-bit numbers stay fine.
const SHIFT_PERIOD: f64 = 1_000.0;

/// How strongly a hit `age` seconds old still shows: it swells in over `rise`
/// seconds, then fades with time constant `fall` from full strength, so the
/// swell-in never lowers the peak.
fn swell(age: f32, rise: f32, fall: f32) -> f32 {
    smoothstep(0.0, rise, age) * (-(age - rise).max(0.0) / fall).exp()
}

type Rgb = [f32; 3];

/// One of Kishimisu's folds, as the parameters the shader blends.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    /// Weights of the distance shapes: circle, hexagon, and diamond.
    pub round: Rgb,
    /// Weights of the outlined rounded square, outlined triangle, and cross.
    pub angular: Rgb,
    /// Rotation per layer: a fixed angle, an angle per layer, and how much it
    /// alternates.
    pub turn: Rgb,
    /// How many cells each layer folds into.
    pub tiling: f32,
    /// How quickly rings fade away from the center.
    pub falloff: f32,
    /// How much of the six-fold mirror and of the log-polar spiral apply.
    pub fold: f32,
    pub spiral: f32,
    /// Rings per unit of distance.
    pub frequency: f32,
    /// The look's color and its accent, in linear light.
    pub base: Rgb,
    pub accent: Rgb,
}

const LAVENDER: Rgb = [0.5, 0.42, 1.0];
const SKY: Rgb = [0.3, 0.72, 1.0];
const MINT: Rgb = [0.3, 0.92, 0.7];
const GOLD: Rgb = [1.0, 0.76, 0.3];
const CORAL: Rgb = [1.0, 0.45, 0.36];
const ROSE: Rgb = [1.0, 0.38, 0.72];

/// What a look starts from before its own shape is set.
const PLAIN: Look = Look {
    round: [0.0; 3],
    angular: [0.0; 3],
    turn: [0.0; 3],
    tiling: 1.5,
    falloff: 1.0,
    fold: 0.0,
    spiral: 0.0,
    frequency: 8.0,
    base: LAVENDER,
    accent: SKY,
};

/// Rings, honeycomb, diamonds, rose mandala, spiral, portal, prisms, and
/// star, each in one color with one accent. The colors walk around the color
/// wheel in order, so each change of look moves to a neighboring hue.
pub const FRACTAL_LOOKS: [Look; LOOKS] = [
    Look {
        round: [1.0, 0.0, 0.0],
        tiling: 1.5,
        falloff: 1.0,
        base: LAVENDER,
        accent: SKY,
        ..PLAIN
    },
    Look {
        round: [0.0, 1.0, 0.0],
        turn: [0.2618, 0.2618, 0.0],
        tiling: 1.48,
        falloff: 0.85,
        base: SKY,
        accent: MINT,
        ..PLAIN
    },
    Look {
        round: [0.0, 0.0, 1.0],
        turn: [FRAC_PI_4, 0.0, 0.0],
        tiling: 1.52,
        falloff: 0.9,
        base: MINT,
        accent: GOLD,
        ..PLAIN
    },
    Look {
        round: [0.72, 0.28, 0.0],
        tiling: 1.45,
        falloff: 0.78,
        fold: 1.0,
        base: GOLD,
        accent: CORAL,
        ..PLAIN
    },
    Look {
        round: [1.0, 0.0, 0.0],
        tiling: 1.42,
        falloff: 0.55,
        spiral: 1.0,
        frequency: 7.0,
        base: CORAL,
        accent: GOLD,
        ..PLAIN
    },
    Look {
        angular: [1.0, 0.0, 0.0],
        turn: [0.0, 0.35, 1.0],
        tiling: 1.5,
        falloff: 0.85,
        base: ROSE,
        accent: CORAL,
        ..PLAIN
    },
    Look {
        angular: [0.0, 1.0, 0.0],
        turn: [0.0, FRAC_PI_3, 0.0],
        tiling: 1.46,
        falloff: 0.82,
        base: LAVENDER,
        accent: ROSE,
        ..PLAIN
    },
    Look {
        round: [0.58, 0.0, 0.0],
        angular: [0.0, 0.0, 0.42],
        turn: [0.0, FRAC_PI_8, 0.0],
        tiling: 1.54,
        falloff: 0.88,
        base: SKY,
        accent: LAVENDER,
        ..PLAIN
    },
];

fn chroma(color: Vec3) -> f32 {
    color.max_element() - color.min_element()
}

/// Keeps a blend of two colors as saturated as its ends, so a change of
/// palette never passes through grey or through the hues between them.
fn vivid(mixed: Vec3, a: Vec3, b: Vec3, t: f32) -> Vec3 {
    let now = chroma(mixed);
    if now < 1e-4 {
        return mixed;
    }
    let want = chroma(a) + (chroma(b) - chroma(a)) * t;
    let grey = (mixed.x + mixed.y + mixed.z) / 3.0;
    let gain = want / now;
    (Vec3::splat(grey) + (mixed - Vec3::splat(grey)) * gain).max(Vec3::ZERO)
}

/// 0 below `low`, 1 above `high`, with a smoother curve than `smoothstep`.
fn smootherstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// The parameters the shader reads, gliding from one look to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub round: Vec3,
    pub angular: Vec3,
    pub turn: Vec3,
    pub base: Vec3,
    pub accent: Vec3,
    pub tiling: f32,
    pub falloff: f32,
    pub fold: f32,
    pub spiral: f32,
    pub frequency: f32,
}

impl Shape {
    pub fn of(look: &Look) -> Self {
        Self {
            round: Vec3::from(look.round),
            angular: Vec3::from(look.angular),
            turn: Vec3::from(look.turn),
            base: Vec3::from(look.base),
            accent: Vec3::from(look.accent),
            tiling: look.tiling,
            falloff: look.falloff,
            fold: look.fold,
            spiral: look.spiral,
            frequency: look.frequency,
        }
    }

    /// `t` of the way from `a` to `b`.
    pub fn blend(a: &Self, b: &Self, t: f32) -> Self {
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        Self {
            round: a.round.lerp(b.round, t),
            angular: a.angular.lerp(b.angular, t),
            turn: a.turn.lerp(b.turn, t),
            base: vivid(a.base.lerp(b.base, t), a.base, b.base, t),
            accent: vivid(a.accent.lerp(b.accent, t), a.accent, b.accent, t),
            tiling: lerp(a.tiling, b.tiling),
            falloff: lerp(a.falloff, b.falloff),
            // Folding changes the whole layout, so it happens in the middle
            // of the morph, while the rest is already moving.
            fold: a.fold + (b.fold - a.fold) * smootherstep(0.25, 0.75, t),
            spiral: lerp(a.spiral, b.spiral),
            frequency: lerp(a.frequency, b.frequency),
        }
    }

    /// Every number the shader reads, for comparing shapes.
    #[cfg(test)]
    fn numbers(&self) -> Vec<f32> {
        [self.round, self.angular, self.turn, self.base, self.accent]
            .iter()
            .flat_map(Vec3::to_array)
            .chain([
                self.tiling,
                self.falloff,
                self.fold,
                self.spiral,
                self.frequency,
            ])
            .collect()
    }
}

/// Everything the shaders need to know about this moment.
#[derive(Debug, Clone)]
pub struct Motion {
    pub shape: Shape,
    /// Per kick: ripple radius, strength (0 once faded), youth, and row.
    pub ripples: [Vec4; KICKS],
    /// Per kick, its waveform from 0 to 1, so every ripple has its own
    /// shape. Row `i` belongs to `ripples[i]`.
    pub shapes: [[f32; WAVEFORM_SAMPLES]; KICKS],
    /// Per snare: direction in radians, age, and strength.
    pub flares: [Vec3; SNARES],
    /// Per hat: sector seed and brightness, 0 once it has faded.
    pub glints: [Vec2; HATS],
    /// The downbeat ring: age and strength.
    pub ring: Vec2,
    /// Age, strength, and seed of the last drop.
    pub drop: Vec3,
    /// How far the rings have flowed outward, in radians of their wave. Kept
    /// in double precision, so that hours of play never stall it.
    pub phase: f64,
    /// The pattern's turn, in radians from 0 to a full turn.
    pub rotation: f32,
    /// Changes whenever a kick stores a new waveform in `shapes`.
    pub shapes_version: u32,
    /// Size of the pattern: the bass swells it and a build tightens it.
    pub scale: f32,
    pub swell: f32,
    /// 1 when a build has drained the light from the edges.
    pub drain: f32,
    /// Overall light: low in quiet passages and when paused.
    pub glow: f32,
    pub tension: f32,
    /// Seconds the scene has run, for the film's grain.
    pub time: f64,
    /// The look being shown, or being moved toward.
    look: usize,
    from: Shape,
    to: Shape,
    progress: f32,
    direction: f32,
    turn_offset: f32,
    turn_target: f32,
    scale_offset: f32,
    scale_target: f32,
    kicks: Hits<KICKS>,
    snares: Hits<SNARES>,
    hats: Hits<HATS>,
    random: Random,
}

impl Default for Motion {
    fn default() -> Self {
        let shape = Shape::of(&FRACTAL_LOOKS[0]);
        let mut motion = Self {
            shape,
            ripples: [Vec4::ZERO; KICKS],
            shapes: [[0.5; WAVEFORM_SAMPLES]; KICKS],
            flares: [Vec3::ZERO; SNARES],
            glints: [Vec2::ZERO; HATS],
            ring: Vec2::new(SPENT, 0.0),
            drop: Vec3::new(SPENT, 0.0, 0.0),
            phase: 0.0,
            rotation: 0.0,
            shapes_version: 0,
            scale: 1.0,
            swell: 0.0,
            drain: 0.0,
            glow: 0.3,
            tension: 0.0,
            time: 0.0,
            look: 0,
            from: shape,
            to: shape,
            progress: 1.0,
            direction: 1.0,
            turn_offset: 0.0,
            turn_target: 0.0,
            scale_offset: 1.0,
            scale_target: 1.0,
            kicks: Hits::new(),
            snares: Hits::new(),
            hats: Hits::new(),
            random: Random::default(),
        };
        motion.publish();
        motion
    }
}

impl Motion {
    /// Bends into look `index`, or jumps straight to it.
    pub fn set_look(&mut self, index: usize, jump: bool) {
        let next = index % LOOKS;
        if jump {
            self.shape = Shape::of(&FRACTAL_LOOKS[next]);
            self.from = self.shape;
            self.to = self.shape;
            self.progress = 1.0;
        } else {
            self.reseed();
            if next != self.look {
                self.from = self.shape;
                self.to = Shape::of(&FRACTAL_LOOKS[next]);
                self.progress = 0.0;
            }
        }
        self.look = next;
    }

    /// Picks a new variation of the current look: its turn, size, and spin.
    pub fn reseed(&mut self) {
        self.direction = if self.random.next() < 0.5 { -1.0 } else { 1.0 };
        self.turn_target = (self.random.next() * 2.0 - 1.0) * 0.6;
        self.scale_target = 1.0 + (self.random.next() * 2.0 - 1.0) * 0.08;
    }

    /// The rotation of the pattern, with this variation's own offset.
    pub fn angle(&self) -> f32 {
        self.rotation + self.turn_offset
    }

    /// The rings' wave phase for the shader, from 0 to a full turn. The wave
    /// repeats every turn, so wrapping it changes nothing on screen.
    pub fn wave(&self) -> f32 {
        self.phase.rem_euclid(f64::from(TAU)) as f32
    }

    /// How far the spiral look has slid the rings, for the shader.
    pub fn shift(&self) -> f32 {
        (self.phase * 0.06).rem_euclid(SHIFT_PERIOD) as f32
    }

    /// Starts over, as the page's scene did each time it was shown: no hits,
    /// ring, drop, bass swell, or drained light left, the size back at its
    /// variation's own, and any change of look finished.
    pub fn show(&mut self) {
        self.kicks = Hits::new();
        self.snares = Hits::new();
        self.hats = Hits::new();
        self.ring = Vec2::new(SPENT, 0.0);
        self.drop = Vec3::new(SPENT, 0.0, 0.0);
        self.swell = 0.0;
        self.drain = 0.0;
        self.scale = self.scale_offset;
        self.progress = 1.0;
        self.shape = Shape::of(&FRACTAL_LOOKS[self.look]);
        self.from = self.shape;
        self.to = self.shape;
        self.publish();
    }

    pub fn update(
        &mut self,
        dt: f32,
        events: &MusicEvents,
        levels: &Levels,
        waveform: &[f32; WAVEFORM_SAMPLES],
    ) {
        self.time += f64::from(dt);
        self.hit(dt, events, waveform);

        if self.progress < 1.0 {
            self.progress = (self.progress + dt / MORPH_SECONDS).min(1.0);
            let t = self.progress;
            let eased = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
            self.shape = Shape::blend(&self.from, &self.to, eased);
        }

        if events.dropped {
            self.drop.z = self.random.next() * 100.0;
            self.reseed();
        }
        let age = events.drop_age.min(SPENT);
        // The drop's light swells in over a few frames rather than switching
        // on; the release it gives the rings needs no such care.
        self.drop.x = age;
        self.drop.y = events.drop_strength * smoothstep(0.0, DROP_RISE, age);
        let release = if age < SPENT {
            events.drop_strength * (-age / 1.2).exp()
        } else {
            0.0
        };

        let bass = levels.bass * (0.3 + events.drive * 0.7);
        let seconds = if bass > self.swell { 0.03 } else { 0.18 };
        self.swell = ease(self.swell, bass, seconds, dt);

        self.ring.x = (self.ring.x + dt).min(SPENT);
        if events.downbeat {
            self.ring = Vec2::new(0.0, 0.45 + events.drive * 0.55);
        }
        self.ring.y *= (-dt / 0.6).exp();

        let tension = events.tension;
        self.tension = tension;
        let drained = smoothstep(0.15, 0.95, tension);
        let seconds = if drained > self.drain { 0.35 } else { 0.06 };
        self.drain = ease(self.drain, drained, seconds, dt);
        let loud = 0.25 + levels.loudness * 0.4 + events.drive * 0.35;
        self.glow = ease(self.glow, loud, 0.4, dt);

        // The rings flow with the groove, almost stop in a build, and rush
        // out when the drop releases them.
        let flow = (0.35 + events.drive * 0.85) * (1.0 - tension * 0.8) + release * 3.0;
        self.phase += f64::from(dt * flow);
        self.turn_offset = ease(self.turn_offset, self.turn_target, 1.5, dt);
        self.scale_offset = ease(self.scale_offset, self.scale_target, 1.5, dt);
        self.rotation = (self.rotation
            + dt * self.direction * (0.035 + events.drive * 0.02) * (1.0 - tension * 0.6))
            .rem_euclid(TAU);
        let scale = self.scale_offset * (1.0 + self.swell * 0.06 - tension * 0.2 + release * 0.08);
        let seconds = if events.drop_age < 1.0 { 0.12 } else { 0.35 };
        self.scale = ease(self.scale, scale, seconds, dt);

        self.publish();
    }

    /// Ages the drum hits and stores new ones.
    fn hit(&mut self, dt: f32, events: &MusicEvents, waveform: &[f32; WAVEFORM_SAMPLES]) {
        self.kicks.age(dt);
        self.snares.age(dt);
        self.hats.age(dt);
        if events.kick.hit {
            let slot = self.kicks.add(events.kick.strength, 0.0);
            self.shapes[slot] = shape(waveform);
            self.shapes_version = self.shapes_version.wrapping_add(1);
        }
        if events.snare.hit {
            let seed = self.random.next() * 100.0;
            self.snares.add(events.snare.strength, seed);
        }
        if events.hat.hit {
            let seed = self.random.next() * 100.0;
            self.hats.add(events.hat.strength, seed);
        }
    }

    fn publish(&mut self) {
        for (row, (ripple, kick)) in self.ripples.iter_mut().zip(&self.kicks.slots).enumerate() {
            let radius = RIPPLE_START + kick.age * RIPPLE_SPEED;
            let fade = 1.0 - smoothstep(0.7, RIPPLE_END, radius);
            *ripple = Vec4::new(
                radius,
                kick.strength * swell(kick.age, 0.06, 0.625) * fade,
                (-kick.age * 4.0).exp(),
                row as f32,
            );
        }
        for (flare, snare) in self.flares.iter_mut().zip(&self.snares.slots) {
            *flare = Vec3::new(
                snare.seed / 100.0 * TAU,
                snare.age,
                if snare.age > 1.2 {
                    0.0
                } else {
                    snare.strength * swell(snare.age, 0.08, 1.0 / 3.0)
                },
            );
        }
        for (glint, hat) in self.glints.iter_mut().zip(&self.hats.slots) {
            let level = hat.strength * swell(hat.age, 0.05, 1.0 / 8.5);
            *glint = Vec2::new(
                (hat.seed * 37.0).floor(),
                if level > 0.01 { level } else { 0.0 },
            );
        }
    }
}

/// A kick's waveform, smoothed and scaled to its own peak, from 0 to 1 as the
/// page stored it in bytes.
fn shape(waveform: &[f32; WAVEFORM_SAMPLES]) -> [f32; WAVEFORM_SAMPLES] {
    let at = |i: isize| {
        let i = i.clamp(0, WAVEFORM_SAMPLES as isize - 1) as usize;
        let sample = waveform[i];
        if sample.is_finite() { sample } else { 0.0 }
    };
    let smooth = |i: usize| {
        let i = i as isize;
        (at(i - 2) + at(i - 1) * 2.0 + at(i) * 3.0 + at(i + 1) * 2.0 + at(i + 2)) / 9.0
    };
    let peak = (0..WAVEFORM_SAMPLES).fold(0.02_f32, |peak, i| peak.max(smooth(i).abs()));
    std::array::from_fn(|i| (127.5 + smooth(i) / peak * 127.5).round() / 255.0)
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    struct Setup {
        motion: Motion,
        events: MusicEvents,
        levels: Levels,
        waveform: [f32; WAVEFORM_SAMPLES],
    }

    impl Setup {
        fn new() -> Self {
            Self {
                motion: Motion::default(),
                events: MusicEvents::default(),
                levels: Levels::default(),
                waveform: [0.0; WAVEFORM_SAMPLES],
            }
        }

        fn step(&mut self, count: usize) {
            for _ in 0..count {
                self.motion
                    .update(DT, &self.events, &self.levels, &self.waveform);
            }
        }
    }

    #[test]
    fn sends_each_kick_out_through_the_rings_as_its_own_ripple_gone_before_the_edge() {
        let mut s = Setup::new();
        s.events.kick.hit = true;
        s.events.kick.strength = 1.0;
        s.step(1);
        s.events.kick.hit = false;
        assert!((s.motion.ripples[0].x - RIPPLE_START).abs() < 0.05);
        assert_eq!(s.motion.ripples[1].y, 0.0);
        // It swells in over a few frames instead of switching on.
        let first = s.motion.ripples[0].y;
        assert!(first < 0.5, "starts at {first}");
        s.step(5);
        assert!(s.motion.ripples[0].y > 0.6);
        let mut last = s.motion.ripples[0].x;
        for _ in 0..90 {
            s.step(1);
            let [radius, strength, ..] = s.motion.ripples[0].to_array();
            assert!(radius > last);
            if radius >= RIPPLE_END {
                assert_eq!(strength, 0.0);
            }
            last = radius;
        }
        assert!(last > RIPPLE_END);
    }

    #[test]
    fn answers_claps_with_one_flare_and_hats_with_glints_and_lets_both_go() {
        let mut s = Setup::new();
        s.events.snare.hit = true;
        s.events.snare.strength = 1.0;
        s.step(1);
        s.events.snare.hit = false;
        s.step(6);
        assert_eq!(s.motion.flares.iter().filter(|f| f.z > 0.5).count(), 1);
        assert!(s.motion.ripples.iter().all(|r| r.y == 0.0));
        s.events.hat.hit = true;
        s.events.hat.strength = 1.0;
        s.step(1);
        s.events.hat.hit = false;
        s.step(4);
        assert!(s.motion.glints.iter().any(|g| g.y > 0.5));
        s.step(90);
        assert!(s.motion.flares.iter().all(|f| f.z == 0.0));
        assert!(s.motion.glints.iter().all(|g| g.y == 0.0));
    }

    #[test]
    fn closes_a_ring_in_on_each_downbeat_without_touching_the_rest() {
        let mut s = Setup::new();
        s.step(30);
        let (phase, scale) = (s.motion.phase, s.motion.scale);
        s.events.downbeat = true;
        s.events.drive = 1.0;
        s.step(1);
        s.events.downbeat = false;
        assert_eq!(s.motion.ring.x, 0.0);
        assert!(s.motion.ring.y > 0.9);
        assert!((s.motion.scale - scale).abs() < 0.01);
        assert!(s.motion.phase - phase < 0.05);
        s.step(120);
        assert!(s.motion.ring.y < 0.05);
    }

    #[test]
    fn swells_with_the_bass_for_as_long_as_it_holds() {
        let mut s = Setup::new();
        s.levels.bass = 1.0;
        s.step(60);
        let held = s.motion.swell;
        assert!(held > 0.25);
        s.step(60);
        assert!((s.motion.swell - held).abs() < 0.01);
        assert!(s.motion.scale > 1.0);
        s.levels.bass = 0.0;
        s.step(60);
        assert!(s.motion.swell < 0.05);
    }

    #[test]
    fn never_pumps_the_whole_picture_on_the_beat() {
        let mut s = Setup::new();
        s.levels.loudness = 0.7;
        s.events.drive = 1.0;
        s.step(120);
        let glow = s.motion.glow;
        for i in 0..120 {
            s.events.kick.hit = i % 30 == 0;
            s.events.kick.strength = 1.0;
            s.events.downbeat = i % 60 == 0;
            s.step(1);
            assert!((s.motion.glow - glow).abs() < 0.01);
        }
    }

    #[test]
    fn tightens_and_slows_the_rings_through_a_build_and_releases_them_on_the_drop() {
        let mut calm = Setup::new();
        let mut tense = Setup::new();
        calm.events.drive = 1.0;
        tense.events.drive = 1.0;
        tense.events.tension = 1.0;
        calm.step(180);
        tense.step(180);
        assert!(tense.motion.drain > 0.95);
        assert!(tense.motion.scale < calm.motion.scale - 0.15);
        let flow = |run: &mut Setup| {
            let before = run.motion.phase;
            run.step(60);
            run.motion.phase - before
        };
        let calm_flow = flow(&mut calm);
        assert!(flow(&mut tense) < calm_flow * 0.4);

        tense.events.tension = 0.0;
        tense.events.dropped = true;
        tense.events.drop_age = 0.0;
        tense.events.drop_strength = 1.0;
        tense.step(1);
        tense.events.dropped = false;
        let before = tense.motion.phase;
        for _ in 0..30 {
            tense.events.drop_age += DT;
            tense.step(1);
        }
        assert!(tense.motion.drain < 0.05);
        assert!(tense.motion.phase - before > calm_flow);
    }

    #[test]
    fn lets_the_drops_light_swell_in_instead_of_switching_on() {
        let mut s = Setup::new();
        s.events.dropped = true;
        s.events.drop_age = 0.0;
        s.events.drop_strength = 1.0;
        s.step(1);
        assert_eq!(s.motion.drop.y, 0.0);
        s.events.dropped = false;
        s.events.drop_age = 0.2;
        s.step(1);
        assert!(s.motion.drop.y > 0.99);
    }

    #[test]
    fn stays_quiet_in_quiet_passages() {
        let mut loud = Setup::new();
        let mut quiet = Setup::new();
        loud.events.drive = 1.0;
        loud.levels.loudness = 0.9;
        quiet.levels.loudness = 0.1;
        loud.step(120);
        quiet.step(120);
        assert!(quiet.motion.glow < loud.motion.glow * 0.5);
    }

    #[test]
    fn bends_each_look_into_the_next_one_set_of_shapes_all_the_way() {
        let mut s = Setup::new();
        let frames = (MORPH_SECONDS / DT).ceil() as usize + 2;
        for next in 1..=LOOKS {
            let look = next % LOOKS;
            s.motion.set_look(look, false);
            let mut previous = s.motion.shape.numbers();
            for _ in 0..frames {
                s.step(1);
                let now = s.motion.shape.numbers();
                // No parameter ever steps: the pattern is one picture that
                // moves.
                for (a, b) in now.iter().zip(&previous) {
                    assert!((a - b).abs() < 0.06, "{a} after {b}");
                }
                previous = now;
            }
            let target = Shape::of(&FRACTAL_LOOKS[look]).numbers();
            for (a, b) in s.motion.shape.numbers().iter().zip(&target) {
                assert!((a - b).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn jumps_to_a_look_at_once() {
        let mut s = Setup::new();
        s.motion.set_look(4, true);
        assert_eq!(s.motion.shape, Shape::of(&FRACTAL_LOOKS[4]));
        s.step(1);
        assert_eq!(s.motion.shape, Shape::of(&FRACTAL_LOOKS[4]));
    }

    #[test]
    fn keeps_a_changing_palette_as_vivid_as_its_ends() {
        let mut s = Setup::new();
        s.motion.set_look(2, false);
        for _ in 0..180 {
            s.step(1);
            assert!(chroma(s.motion.shape.base) > 0.45);
        }
    }

    #[test]
    fn gives_every_look_its_own_color_and_accent() {
        for look in &FRACTAL_LOOKS {
            assert_ne!(look.base, look.accent);
        }
        let pairs: std::collections::HashSet<String> = FRACTAL_LOOKS
            .iter()
            .map(|l| format!("{:?}{:?}", l.base, l.accent))
            .collect();
        assert_eq!(pairs.len(), LOOKS);
    }

    #[test]
    fn never_twitches_hits_drops_and_new_variations_only_glide_the_view() {
        let mut s = Setup::new();
        // Always draws 0.95, so the variation turns the other way and far.
        s.step(60);
        s.events.kick.hit = true;
        s.events.snare.hit = true;
        s.events.downbeat = true;
        s.events.kick.strength = 1.0;
        s.events.snare.strength = 1.0;
        s.events.dropped = true;
        s.events.drop_strength = 1.0;
        s.events.drop_age = 0.0;
        s.motion.reseed();
        for _ in 0..240 {
            let (angle, scale) = (s.motion.angle(), s.motion.scale);
            s.step(1);
            s.events.kick.hit = false;
            s.events.snare.hit = false;
            s.events.downbeat = false;
            s.events.dropped = false;
            s.events.drop_age += DT;
            // The pattern repeats every turn, so only the change matters.
            let turned = (s.motion.angle() - angle + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
            assert!(turned.abs() < 0.01);
            assert!((s.motion.scale - scale).abs() < 0.02);
        }
    }

    #[test]
    fn stores_each_kicks_waveform_scaled_to_its_peak() {
        let mut s = Setup::new();
        s.waveform = std::array::from_fn(|i| 0.1 * (i as f32 * 0.2).sin());
        s.events.kick.hit = true;
        s.events.kick.strength = 1.0;
        s.step(1);
        let wave = s.motion.shapes[0];
        let high = wave.iter().copied().fold(0.0, f32::max);
        let low = wave.iter().copied().fold(1.0, f32::min);
        assert!(high > 0.97 && low < 0.03, "{low} to {high}");
        assert!(s.motion.shapes[1].iter().all(|&v| (v - 0.5).abs() < 1e-6));
        assert_eq!(s.motion.ripples[0].w, 0.0);
    }

    #[test]
    fn survives_a_track_that_has_never_dropped() {
        // `drop_age` starts out infinite.
        let mut s = Setup::new();
        s.step(10);
        assert_eq!(s.motion.drop.x, SPENT);
        assert!(s.motion.phase.is_finite() && s.motion.scale.is_finite());
    }

    #[test]
    fn keeps_flowing_after_hours_of_play() {
        let mut s = Setup::new();
        // A build almost stops the rings, which is when a 32-bit phase would
        // stall at this size.
        s.events.tension = 1.0;
        s.motion.phase = 2.0e4;
        let before = (s.motion.wave(), s.motion.shift());
        s.step(120);
        let after = (s.motion.wave(), s.motion.shift());
        assert!(s.motion.phase > 2.0e4);
        assert!(
            (after.0 - before.0).abs() > 1e-3,
            "{before:?} then {after:?}"
        );
        assert!(
            (after.1 - before.1).abs() > 1e-5,
            "{before:?} then {after:?}"
        );
        assert!((0.0..TAU).contains(&after.0) && after.1 < 1_000.0);
        // Hours of turning stay a single turn.
        s.motion.rotation = 3.0 * TAU;
        s.step(1);
        assert!((0.0..TAU).contains(&s.motion.rotation));
    }

    #[test]
    fn starts_over_each_time_it_is_shown_keeping_its_look() {
        let mut s = Setup::new();
        s.motion.set_look(3, true);
        s.events.kick.hit = true;
        s.events.kick.strength = 1.0;
        s.events.snare.hit = true;
        s.events.snare.strength = 1.0;
        s.events.downbeat = true;
        s.levels.bass = 1.0;
        s.events.tension = 1.0;
        s.step(30);
        s.motion.set_look(5, false);
        s.step(10);
        s.motion.show();
        assert!(s.motion.ripples.iter().all(|r| r.y == 0.0));
        assert!(s.motion.flares.iter().all(|f| f.z == 0.0));
        assert_eq!(s.motion.ring.y, 0.0);
        assert_eq!(s.motion.drop.y, 0.0);
        assert_eq!(s.motion.swell, 0.0);
        assert_eq!(s.motion.drain, 0.0);
        // The change of look to 5 is over, not left half done.
        assert_eq!(s.motion.shape, Shape::of(&FRACTAL_LOOKS[5]));
    }

    #[test]
    fn hits_peak_at_full_strength_after_swelling_in() {
        for (rise, fall) in [(0.06, 0.625), (0.08, 1.0 / 3.0), (0.05, 1.0 / 8.5)] {
            let peak = (0..200)
                .map(|i| swell(i as f32 / 1000.0, rise, fall))
                .fold(0.0, f32::max);
            assert!((peak - 1.0).abs() < 1e-3, "peaks at {peak}");
            assert_eq!(swell(0.0, rise, fall), 0.0);
        }
    }
}
