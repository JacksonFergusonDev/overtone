//! Moves the Kaleidoscope: a machine of metal blocks laid out by folding
//! mirrors, standing over a furnace. Each musical event works its own part of
//! the machine, in its own way.
//!
//! | Music          | Kaleidoscope                                              |
//! | -------------- | --------------------------------------------------------- |
//! | Kick           | A figure of blocks is punched up, another one each time   |
//! | Bass           | The furnace below burns higher, for as long as it lasts   |
//! | Mids           | Inlaid lines light up, each block on its own notes        |
//! | Vocals         | A beam of light stands on the heart in the middle         |
//! | Snare or clap  | A third of the blocks tip like slats and flash the accent |
//! | Hats           | Sparks jump from the seams, and single blocks glint       |
//! | Highs          | Embers rise out of the seams                              |
//! | Downbeat       | The mirrors turn one step, and the pattern refolds        |
//! | Build          | The mirrors close in, the blocks sink shut, a spire grows |
//! |                | out of the middle, and the camera comes down to it        |
//! | Drop           | The mirrors spring open, blocks tear loose and hang over  |
//! |                | the blazing furnace, and the camera sweeps up             |
//!
//! Nothing that holds the machine's shape follows the bass: a rolling bass
//! line swings its level several times a second, which would shake the whole
//! picture. It also sets off the kick detector, so `KickGate` sorts out the
//! hits that fall where a kick would.

// Table indices are small and the shaders read f32, so these casts cannot
// lose anything that matters.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::f32::consts::{FRAC_PI_2, TAU};

use super::LOOKS;
use super::looks::{KALEIDOSCOPE_LOOKS, Shape, bell};
use super::wall::{Bond, FIGURES, Flight, Shown, Spot, Wall};
use crate::events::MusicEvents;
use crate::frame::SPECTRUM_BINS;
use crate::gpu::{Vec2, Vec3, Vec4};
use crate::hits::{Hits, Random, SPENT};
use crate::levels::{Levels, ease, smoothstep};
use crate::music::Moment;

/// Bursts of sparks in the air at once.
pub const HATS: usize = 6;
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
/// The height the camera turns about.
pub const FOCUS: f32 = 0.22;

/// Seconds a change of look takes.
pub const MORPH_SECONDS: f32 = 3.0;
/// Seconds a step of the mirrors takes to cover 63% of the way.
const STEP_SECONDS: f32 = 0.17;
/// Without a bar grid, the mirrors step on a kick at least this far apart.
const UNGRIDDED_STEP: f32 = 1.9;
/// Groups of notes the inlays listen to.
const NOTES: usize = 24;
/// Seconds after which the embers' clock starts over. Every ember lives a
/// whole number of times in it, so the restart doesn't show.
pub const EMBER_CLOCK: f32 = 64.0;

/// Tells kicks from the notes of a bass line.
#[derive(Debug, Clone)]
struct KickGate {
    since: f32,
}

impl KickGate {
    /// Two kicks are never closer than this, but the notes of a rolling bass
    /// line often are.
    const CLOSEST: f32 = 0.2;

    /// How hard a kick just landed, 0 when none did. `phase` is the playhead's
    /// place in the bar.
    fn strength(&mut self, dt: f32, events: &MusicEvents, phase: Option<f32>) -> f32 {
        self.since += dt;
        if !events.kick.hit || self.since < Self::CLOSEST {
            return 0.0;
        }
        // Kicks fall on beats, next most often halfway between them. What
        // falls off the grid is most likely bass.
        let likely = phase.map_or(0.85, |phase| {
            let at = phase * 16.0;
            let (step, off) = (at.round() as usize, (at - at.round()).abs());
            let place = match step % 4 {
                0 => 1.0,
                2 => 0.85,
                _ => 0.65,
            };
            place * (1.0 - off * 0.5)
        });
        let strength = smoothstep(0.42, 0.8, events.kick.strength * likely);
        if strength > 0.05 {
            self.since = 0.0;
            strength
        } else {
            0.0
        }
    }
}

/// Where the camera stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub eye: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub ahead: Vec3,
}

impl Camera {
    /// Length of the lens, in half screen heights.
    pub const LENS: f32 = 2.9;

    /// Looking at the middle from `distance`, `tilt` from straight above.
    fn orbit(around: f32, tilt: f32, distance: f32) -> Self {
        let (sin, cos) = tilt.sin_cos();
        let out = Vec3::new(around.cos(), around.sin(), 0.0);
        let back = out * sin + Vec3::Z * cos;
        Self {
            eye: Vec3::Z * FOCUS + back * distance,
            right: Vec3::new(-out.y, out.x, 0.0),
            up: Vec3::Z * sin - out * cos,
            ahead: -back,
        }
    }
}

/// Everything the shaders need to know about this moment.
#[derive(Debug, Clone)]
pub struct Motion {
    pub shape: Shape,
    pub wall: Wall,
    pub camera: Camera,
    /// Per ring, from the middle out: height of the blocks, how much heights
    /// differ, the light under them, and how far the hits move them.
    pub rings: [Vec4; RINGS],
    /// Per ring, a height that no block within `CLEARANCE` of it reaches.
    pub tops: [f32; RINGS],
    /// Per inner fold: where its mirrors stand.
    pub folds: [Vec2; FOLDS],
    /// Per burst of sparks: where it starts, its age, and its strength.
    pub sparks: [Vec4; HATS],
    /// Where the key light stands, as an angle.
    pub lamp: f32,
    /// How high the furnace burns.
    pub fire: f32,
    pub highs: f32,
    /// How bright and how tall the beam on the heart is.
    pub beam: Vec2,
    pub drain: f32,
    /// Overall light: low in quiet passages and when paused.
    pub glow: f32,
    /// The embers' clock, up to `EMBER_CLOCK`.
    pub embers: f32,
    /// How long ago the last drop was, and how big.
    pub flight: Flight,
    /// Seconds the scene has run, for the film's grain.
    pub time: f64,
    gate: KickGate,
    reach: f32,
    /// Each fold's place on its swing, where it is heading, and how fast.
    swing: [f32; FOLDS],
    swing_to: [f32; FOLDS],
    since_step: f32,
    steps: usize,
    around: f32,
    /// The camera's tilt and distance, each eased twice so that it starts as
    /// gently as it stops.
    view: Vec2,
    view_to: Vec2,
    vocal: f32,
    notes: [f32; NOTES],
    usual: [f32; NOTES],
    look: usize,
    from: Shape,
    to: Shape,
    progress: f32,
    hats: Hits<HATS>,
    spots: [Vec2; HATS],
    kicked: usize,
    clapped: usize,
    random: Random,
}

impl Default for Motion {
    fn default() -> Self {
        let shape = Shape::of(&KALEIDOSCOPE_LOOKS[0]);
        let swing = [0.4, 2.1, 3.9, 5.2];
        let view = Vec2::new(shape.tilt, Self::DISTANCE);
        let mut motion = Self {
            shape,
            wall: Wall::new(),
            camera: Camera::orbit(0.0, view.x, view.y),
            rings: [Vec4::ZERO; RINGS],
            tops: [0.0; RINGS],
            folds: [Vec2::ZERO; FOLDS],
            sparks: [Vec4::ZERO; HATS],
            lamp: 0.8,
            fire: 0.0,
            highs: 0.0,
            beam: Vec2::ZERO,
            drain: 0.0,
            glow: 0.3,
            embers: 0.0,
            flight: Flight {
                strength: 0.0,
                age: SPENT,
            },
            time: 0.0,
            gate: KickGate { since: SPENT },
            reach: 0.6,
            swing,
            swing_to: swing,
            since_step: 0.0,
            steps: 0,
            around: -1.2,
            view,
            view_to: view,
            vocal: 0.0,
            notes: [0.0; NOTES],
            usual: [0.3; NOTES],
            look: 0,
            from: shape,
            to: shape,
            progress: 1.0,
            hats: Hits::new(),
            spots: [Vec2::ZERO; HATS],
            kicked: 0,
            clapped: 0,
            random: Random::default(),
        };
        motion.publish();
        motion
    }
}

impl Motion {
    /// The camera's usual distance from the middle.
    const DISTANCE: f32 = 3.1;

    /// Folds into look `index`, or jumps straight to it.
    pub fn set_look(&mut self, index: usize, jump: bool) {
        let next = index % LOOKS;
        let to = Shape::of(&KALEIDOSCOPE_LOOKS[next]);
        if jump {
            self.shape = to;
            self.from = to;
            self.to = to;
            self.progress = 1.0;
            self.view = Vec2::new(to.tilt, Self::DISTANCE);
            self.view_to = self.view;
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

    /// Starts over, without the hits and the fire of the last time it was
    /// shown. The look and the mirrors stay.
    pub fn show(&mut self) {
        self.wall.settle();
        self.hats = Hits::new();
        self.flight = Flight {
            strength: 0.0,
            age: SPENT,
        };
        self.fire = 0.0;
        self.highs = 0.0;
        self.vocal = 0.0;
        self.beam = Vec2::ZERO;
        self.drain = 0.0;
        self.notes = [0.0; NOTES];
        self.swing = self.swing_to;
        self.progress = 1.0;
        self.shape = self.to;
        self.view = Vec2::new(self.to.tilt, Self::DISTANCE);
        self.view_to = self.view;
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

    pub fn update(&mut self, dt: f32, moment: &Moment) {
        let (events, levels) = (moment.events, moment.levels);
        self.time += f64::from(dt);
        self.flight = Flight {
            strength: events.drop_strength,
            age: events.drop_age.min(SPENT),
        };
        self.change_look(dt);
        let kick = self.gate.strength(dt, events, moment.beat.phase);
        self.move_mirrors(dt, events, kick);
        self.burn(dt, events, levels, moment.beat.music.vocal);
        self.listen(dt, &moment.frame.spectrum, levels.mids);
        self.hit(dt, events, kick);
        let flight = Flight {
            strength: self.flight.strength * (0.5 + 0.5 * self.glow).min(1.0),
            ..self.flight
        };
        let bond = self.bond();
        self.wall.update(dt, bond, &self.notes, flight);
        self.fly(dt);
        self.publish();
    }

    fn change_look(&mut self, dt: f32) {
        if self.progress >= 1.0 {
            return;
        }
        self.progress = (self.progress + dt / MORPH_SECONDS).min(1.0);
        let t = self.progress;
        let eased = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        self.shape = if self.progress < 1.0 {
            Shape::blend(&self.from, &self.to, eased)
        } else {
            self.to
        };
    }

    fn move_mirrors(&mut self, dt: f32, events: &MusicEvents, kick: f32) {
        self.since_step += dt;
        if events.dropped {
            self.turn_mirrors(1.8);
        } else if events.downbeat
            || (!events.on_grid() && kick > 0.0 && self.since_step > UNGRIDDED_STEP)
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
    }

    /// Everything that burns: the furnace, the heart, and the embers.
    fn burn(&mut self, dt: f32, events: &MusicEvents, levels: &Levels, vocal: f32) {
        let follow = |from: f32, to: f32, rise: f32, fall: f32| {
            ease(from, to, if to > from { rise } else { fall }, dt)
        };
        // Quick to catch and slow to die down, so that the notes of a rolling
        // bass line run together into one steady fire.
        let bass = levels.bass * (0.3 + events.drive * 0.7);
        self.fire = follow(self.fire, bass, 0.1, 0.6);
        self.reach = ease(self.reach, 0.95 - events.bass_pitch * 0.5, 0.4, dt);
        self.highs = follow(self.highs, levels.highs, 0.1, 0.5);
        self.vocal = follow(self.vocal, vocal, 0.2, 0.6);
        self.drain = follow(
            self.drain,
            smoothstep(0.08, 0.9, events.tension),
            0.45,
            0.16,
        );
        let loud = 0.2 + levels.loudness * 0.45 + events.drive * 0.35;
        self.glow = ease(self.glow, loud, 0.4, dt);

        let Flight { strength, age } = self.flight;
        let flare = strength * smoothstep(0.0, 0.15, age) * (-age / 0.9).exp();
        self.beam = Vec2::new(
            self.vocal * 0.35 * self.glow + self.drain * 0.9 + flare * 1.3,
            0.5 + self.vocal * 0.3 + self.drain * 0.9 + flare * 0.8,
        );
        self.embers = (self.embers + dt).rem_euclid(EMBER_CLOCK);
    }

    /// Which notes stand out from what this track usually plays.
    fn listen(&mut self, dt: f32, spectrum: &[f32; SPECTRUM_BINS], mids: f32) {
        // From above the bass up to where only hiss is left.
        let (low, high) = (SPECTRUM_BINS / 4, SPECTRUM_BINS * 4 / 5);
        for (i, (note, usual)) in self.notes.iter_mut().zip(&mut self.usual).enumerate() {
            let bin = |i: usize| low + (high - low) * i / NOTES;
            let bins = &spectrum[bin(i)..bin(i + 1).max(bin(i) + 1)];
            let level = bins.iter().sum::<f32>() / bins.len() as f32;
            *usual = ease(*usual, level, 4.0, dt).max(0.05);
            let stands_out = smoothstep(0.85, 1.6, level / *usual);
            *note = (0.12 + 0.88 * stands_out) * mids;
        }
    }

    /// Hands each new drum hit to the part of the machine it works.
    fn hit(&mut self, dt: f32, events: &MusicEvents, kick: f32) {
        let force = 0.45 + 0.55 * self.glow.min(1.0);
        // The blocks are held down while a build presses on them.
        let held = 1.0 - self.drain * 0.55;
        if kick > 0.0 || events.snare.hit {
            let picture = self.picture();
            let bond = self.bond();
            if kick > 0.0 {
                // Near, far, and in between, so no two in a row land alike.
                let spots = self.spots_at([0.34, 0.72, 0.52, 0.2][self.kicked % 4]);
                let shown = Shown {
                    picture: &picture,
                    spots: &spots,
                };
                self.wall
                    .punch(bond, &shown, self.kicked % FIGURES, kick * force * held);
                self.kicked = self.kicked.wrapping_add(1);
            }
            if events.snare.hit {
                let out = 0.15 + self.random.next() * 0.5;
                let spots = self.spots_at(out);
                let shown = Shown {
                    picture: &picture,
                    spots: &spots,
                };
                let strength = events.snare.strength * force * held;
                self.wall.shutter(bond, &shown, self.clapped, strength);
                self.clapped = self.clapped.wrapping_add(1);
            }
        }
        self.hats.age(dt);
        if events.hat.hit {
            let strength = events.hat.strength * force;
            self.wall.glint(60, strength, &mut self.random);
            let out = 0.3 + self.random.next() * 0.55;
            let at = self.somewhere(out);
            let slot = self.hats.add(strength, 0.0);
            self.spots[slot] = at;
        }
    }

    /// A point `out` from the middle, at a random angle in the first quarter.
    fn somewhere(&mut self, out: f32) -> Vec2 {
        Vec2::from_angle(self.random.next() * FRAC_PI_2) * out
    }

    /// A few places on the wall that the mirrors show `out` from the middle.
    fn spots_at(&mut self, out: f32) -> [Spot; 4] {
        std::array::from_fn(|_| {
            let at = self.somewhere(out);
            Spot {
                wall: self.fold(at),
                out,
            }
        })
    }

    /// Points spread evenly over a quarter of the picture, which the mirrors
    /// repeat.
    fn picture(&self) -> [Spot; 192] {
        std::array::from_fn(|i| {
            let out = ((i as f32 + 0.5) / 192.0).sqrt() * 0.95;
            let turn = (i as f32 * 0.618_034).fract() * FRAC_PI_2;
            Spot {
                wall: self.fold(Vec2::from_angle(turn) * out),
                out,
            }
        })
    }

    /// Where the mirrors show a point of the plane, as `fold` in
    /// `blocks.wgsl` works it out.
    fn fold(&self, at: Vec2) -> Vec2 {
        let mut at = at.abs();
        for angle in self.shape.mirrors.to_array() {
            let normal = Vec2::new(-angle.sin(), angle.cos());
            at -= 2.0 * at.dot(normal).max(0.0) * normal;
        }
        let turn = Vec2::from_angle(-self.shape.turn);
        for fold in &self.folds {
            at = turn.rotate(at.abs() - *fold);
        }
        at
    }

    fn bond(&self) -> Bond {
        Bond {
            cell: self.shape.cell,
            shift: self.shape.bond,
        }
    }

    /// The camera circles at its own pace whatever the music does, comes down
    /// to the spire in a build, and sweeps up when the drop opens the mirrors.
    fn fly(&mut self, dt: f32) {
        self.around = (self.around + dt * 0.045).rem_euclid(TAU);
        self.lamp = (self.lamp + dt * 0.13).rem_euclid(TAU);
        let Flight { strength, age } = self.flight;
        let above = strength * smoothstep(0.0, 0.6, age) * (1.0 - smoothstep(2.5, 9.0, age));
        let tilt = self.shape.tilt + 0.09 * (self.around * 2.0).sin();
        let to = Vec2::new(
            tilt + (1.02 - tilt) * self.drain - (tilt - 0.24) * above,
            Self::DISTANCE * (1.0 - 0.24 * self.drain + 0.1 * above),
        );
        // Faster up than down: the drop should open the view while it lands.
        let seconds = 0.7 - 0.25 * above;
        let glide = |from: f32, to: f32| ease(from, to, seconds, dt);
        self.view_to = Vec2::new(glide(self.view_to.x, to.x), glide(self.view_to.y, to.y));
        self.view = Vec2::new(
            glide(self.view.x, self.view_to.x),
            glide(self.view.y, self.view_to.y),
        );
        self.camera = Camera::orbit(self.around, self.view.x, self.view.y);
    }

    /// Works out what the shader reads.
    fn publish(&mut self) {
        // Each mirror stands nearer than the one before, and a build draws
        // them all in.
        let mut near = self.shape.spread * (1.0 - 0.42 * self.drain);
        for (fold, swing) in self.folds.iter_mut().zip(&self.swing) {
            let place = Vec2::new(0.5 + 0.2 * swing.sin(), 0.28 + 0.2 * swing.cos());
            *fold = place * near;
            near *= 0.62;
        }
        for ((spark, hat), spot) in self
            .sparks
            .iter_mut()
            .zip(&self.hats.slots)
            .zip(&self.spots)
        {
            let live = hat.age < 1.2;
            let strength = if live { hat.strength } else { 0.0 };
            *spark = Vec4::new(spot.x, spot.y, hat.age, strength);
        }

        let Flight { strength, age } = self.flight;
        let flood = strength * smoothstep(0.0, 0.18, age) * (-age / 2.2).exp();
        let standing = 0.6 + self.glow * 0.4;
        for (i, ring) in self.rings.iter_mut().enumerate() {
            let r = i as f32 / (RINGS - 1) as f32 * REACH;
            let edge = 1.0 - smoothstep(0.75, 1.5, r);
            let sunk = 1.0 - self.drain * (0.6 + 0.25 * smoothstep(0.1, 0.5, r));
            let height = self.shape.height(r) * standing * sunk
                + self.drain * (0.62 * bell(r, 0.0, 0.13) + 0.12 * bell(r, 0.0, 0.3));
            let rough = self.shape.jitter * edge * standing * sunk * (1.0 - self.drain * 0.7);

            // The heart always burns, the bass feeds the fire around it, and
            // a build draws it all back in.
            let heart = (0.55 + self.vocal * 0.3 + self.drain * 1.5) * bell(r, 0.0, 0.2);
            let bed = 0.24 * bell(r, 0.0, 0.7) + 0.03 * edge;
            let bass = self.fire * 1.2 * bell(r, 0.0, self.reach);
            let drained = 1.0 - self.drain * 0.94 * smoothstep(0.1, 0.5, r);
            let light =
                (heart + bed + bass + flood * 1.7 * bell(r, 0.0, 0.85)) * self.glow * drained;
            let loose = 1.0 - smoothstep(0.7, 1.15, r);
            *ring = Vec4::new(height, rough, light, loose);
        }

        let most = self.wall.reach(self.bond());
        let window = (CLEARANCE / REACH * (RINGS - 1) as f32).ceil() as usize + 1;
        for (i, top) in self.tops.iter_mut().enumerate() {
            let near = i.saturating_sub(window)..(i + window + 1).min(RINGS);
            *top = self.rings[near].iter().fold(0.012, |top: f32, ring| {
                top.max(ring.x + ring.y + ring.w * most)
            });
        }
    }

    /// The most any block can stand out, where the shader starts looking.
    pub fn ceiling(&self) -> f32 {
        self.tops.iter().fold(0.0_f32, |top, t| top.max(*t)) + 0.01
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::super::wall::{LAYER, LAYERS, SIDE};
    use super::*;
    use crate::frame::{BeatState, Frame};

    const DT: f32 = 1.0 / 60.0;

    #[derive(Default)]
    struct Setup {
        motion: Motion,
        events: MusicEvents,
        levels: Levels,
        beat: BeatState,
        frame: Frame,
    }

    impl Setup {
        fn step(&mut self, count: usize) {
            for _ in 0..count {
                let moment = Moment {
                    frame: &self.frame,
                    beat: &self.beat,
                    events: &self.events,
                    levels: &self.levels,
                };
                self.motion.update(DT, &moment);
                self.events.kick.hit = false;
                self.events.snare.hit = false;
                self.events.hat.hit = false;
                self.events.downbeat = false;
                self.events.dropped = false;
                self.events.drop_age += DT;
            }
        }

        fn kick(&mut self, strength: f32) {
            self.events.kick.hit = true;
            self.events.kick.strength = strength;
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

        fn stands_out(&self) -> f32 {
            self.motion.wall.reach(self.motion.bond())
        }
    }

    #[test]
    fn a_rolling_bass_line_feeds_the_fire_and_moves_nothing() {
        let mut s = Setup::default();
        s.events.drive = 1.0;
        s.levels.loudness = 0.8;
        // Sixteenths at 174 BPM: the level swings and every note off the grid
        // looks a little like a kick.
        s.levels.bass = 0.7;
        s.step(240);
        let heights = s.motion.rings.map(|ring| ring.x);
        let fire = s.motion.fire;
        let (mut low, mut high) = (fire, fire);
        for frame in 0..240 {
            s.levels.bass = if frame / 5 % 2 == 0 { 0.95 } else { 0.35 };
            if frame % 10 == 0 {
                s.beat.phase = Some(0.03 + (frame / 10 % 4) as f32 * 0.25);
                s.kick(0.52);
            }
            s.step(1);
            assert!(s.stands_out() < 0.05, "blocks jump {}", s.stands_out());
            for (now, before) in s.motion.rings.iter().zip(&heights) {
                assert!((now.x - before).abs() < 0.002, "the relief moves");
            }
            if frame > 60 {
                low = low.min(s.motion.fire);
                high = high.max(s.motion.fire);
            }
        }
        assert!(low > 0.6, "the fire goes out between notes: {low}");
        assert!(high - low < 0.3, "the fire flickers from {low} to {high}");
    }

    #[test]
    fn a_kick_on_the_beat_punches_blocks_up_and_the_relief_stays() {
        let mut s = Setup::default();
        s.step(30);
        let before = s.motion.rings.map(|ring| ring.x);
        s.beat.phase = Some(0.25);
        s.kick(0.9);
        s.step(8);
        assert!(s.stands_out() > 0.07, "{}", s.stands_out());
        for (now, before) in s.motion.rings.iter().zip(&before) {
            assert!((now.x - before).abs() < 0.01);
        }
    }

    #[test]
    fn two_kicks_in_a_row_strike_different_blocks() {
        let mut s = Setup::default();
        let mut struck = Vec::new();
        for _ in 0..2 {
            s.beat.phase = Some(0.5);
            s.kick(1.0);
            s.step(7);
            let high: Vec<bool> = s
                .motion
                .wall
                .parts
                .iter()
                .map(|p| p.stand.x > 0.04)
                .collect();
            assert!(high.iter().any(|h| *h));
            struck.push(high);
            s.step(90);
        }
        assert_ne!(struck[0], struck[1]);
    }

    #[test]
    fn no_hit_moves_the_whole_picture_however_the_mirrors_stand() {
        for look in 0..LOOKS {
            let mut s = Setup::default();
            s.motion.set_look(look, true);
            let (mut seen, mut most) = (0.0, 0.0_f32);
            for hit in 0..24 {
                s.events.downbeat = true;
                s.step(60);
                let clap = hit % 2 == 1;
                if clap {
                    s.events.snare.hit = true;
                    s.events.snare.strength = 1.0;
                } else {
                    s.kick(1.0);
                }
                s.step(8);
                let bond = s.motion.bond();
                let moved = s
                    .motion
                    .picture()
                    .iter()
                    .filter(|at| {
                        let layer = ((at.out / LAYER).round() as usize).min(LAYERS - 1);
                        let i = layer * SIDE * SIDE + bond.block_at(at.wall);
                        let part = s.motion.wall.parts[i];
                        part.lit.x.max(part.lit.y) > 0.2
                    })
                    .count() as f32
                    / 192.0;
                seen += moved / 24.0;
                most = most.max(moved);
            }
            // A hit on all of the widest ring covers about a third.
            assert!(
                most < 0.35,
                "look {look}: a hit moves {most} of the picture"
            );
            assert!(seen > 0.04, "look {look}: hits move only {seen}");
        }
    }

    #[test]
    fn claps_tip_blocks_and_hats_throw_sparks() {
        let mut s = Setup::default();
        s.events.snare.hit = true;
        s.events.snare.strength = 1.0;
        s.step(8);
        let tipped = |s: &Setup| {
            let slope = |p: &super::super::wall::Part| p.stand.z.hypot(p.stand.w);
            s.motion.wall.parts.iter().map(slope).fold(0.0, f32::max)
        };
        assert!(tipped(&s) > 0.1, "{}", tipped(&s));
        assert!(s.motion.sparks.iter().all(|spark| spark.w == 0.0));
        s.step(180);
        assert!(tipped(&s) < 0.01);
        s.events.hat.hit = true;
        s.events.hat.strength = 1.0;
        s.step(3);
        assert!(s.motion.sparks.iter().any(|spark| spark.w > 0.3));
        assert!(tipped(&s) < 0.01);
    }

    #[test]
    fn a_strike_lands_where_the_mirrors_show_it() {
        let s = Setup::default();
        let at = Vec2::new(0.31, 0.44);
        let shown = s.motion.fold(at);
        // Every reflection of a point shows the same spot of the wall.
        for copy in [
            Vec2::new(-at.x, at.y),
            Vec2::new(at.x, -at.y),
            Vec2::new(at.y, at.x),
        ] {
            assert!(s.motion.fold(copy).distance(shown) < 1e-5);
        }
    }

    #[test]
    fn low_notes_light_the_seams_further_out_than_high_ones() {
        let lit = |pitch: f32, bass: f32| {
            let mut s = Setup::default();
            s.events.drive = 1.0;
            s.events.bass_pitch = pitch;
            s.levels.bass = bass;
            s.step(180);
            s.at(0.7).z
        };
        assert!(lit(0.0, 1.0) > lit(1.0, 1.0) * 1.4);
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
            s.kick(1.0);
            s.step(30);
        }
        assert!((1..=2).contains(&s.motion.steps), "{}", s.motion.steps);
    }

    #[test]
    fn a_build_closes_the_mirrors_round_a_spire_and_the_drop_lets_go() {
        let mut s = Setup::default();
        s.events.drive = 1.0;
        s.levels.loudness = 0.7;
        s.step(180);
        let (heart, far, view) = (s.at(0.0), s.at(0.7), s.motion.view);
        let wide = s.motion.folds[0].length();
        s.events.tension = 1.0;
        s.step(240);
        assert!(s.at(0.7).z < far.z * 0.2, "the rim stays lit");
        assert!(s.at(0.7).x < far.x * 0.6 && s.at(0.0).x > heart.x + 0.2);
        assert!(s.motion.folds[0].length() < wide * 0.75);
        assert!(s.motion.view.x > view.x + 0.2, "the camera stays up");
        assert!(s.stands_out() < 0.01);
        s.events.tension = 0.0;
        s.drop();
        s.step(1);
        assert!(s.stands_out() < 0.05, "switches on");
        s.step(40);
        assert!(s.stands_out() > 0.2, "nothing tears loose");
        assert!(s.at(0.7).z > far.z, "the light does not come back");
        s.step(60);
        assert!(s.motion.view.x < view.x, "the camera does not rise");
    }

    #[test]
    fn the_camera_keeps_the_subject_centered_and_glides() {
        let mut s = Setup::default();
        s.step(60);
        s.drop();
        s.kick(1.0);
        let middle = Vec3::Z * FOCUS;
        let mut before: Option<(Vec3, Vec3)> = None;
        for frame in 0..360 {
            s.events.tension = if frame > 200 { 1.0 } else { 0.0 };
            let eye = s.motion.camera.eye;
            s.step(1);
            let camera = s.motion.camera;
            let to_middle = (middle - camera.eye).normalize();
            assert!(to_middle.distance(camera.ahead) < 1e-4);
            assert!(camera.right.cross(camera.up).distance(-camera.ahead) < 1e-4);
            let speed = camera.eye - eye;
            assert!(speed.length() < 0.06, "jumps {}", speed.length());
            if let Some((_, last)) = before {
                assert!(speed.distance(last) < 0.006, "jerks");
            }
            before = Some((eye, speed));
        }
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
            loud.kick(1.0);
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
    fn starts_over_each_time_it_is_shown_keeping_its_look() {
        let mut s = Setup::default();
        s.kick(1.0);
        s.levels.bass = 1.0;
        s.events.tension = 1.0;
        s.drop();
        s.step(20);
        s.motion.set_look(2, false);
        s.step(5);
        s.motion.show();
        assert_eq!((s.motion.fire, s.motion.drain), (0.0, 0.0));
        assert_eq!(s.stands_out(), 0.0);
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
        s.kick(1.0);
        s.step(30);
        let most = s.stands_out();
        for i in 0..RINGS {
            for j in 0..RINGS {
                if i.abs_diff(j) as f32 * REACH / (RINGS - 1) as f32 <= CLEARANCE {
                    let ring = s.motion.rings[j];
                    assert!(s.motion.tops[i] >= ring.x + ring.y + ring.w * most);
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
        assert!((0.0..EMBER_CLOCK).contains(&s.motion.embers));
        assert!(s.motion.ceiling() < 1.5);
    }
}
