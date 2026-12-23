//! Moves the Pulsar scene: each musical event drives its own part, so the
//! shaders never have to guess what a level means. A port of the page's
//! former `pulsarMotion.ts`.
//!
//! | Music          | Pulsar                                                |
//! | -------------- | ----------------------------------------------------- |
//! | Kick           | A wave across the disk, shaped by its waveform        |
//! | Bass           | The magnetic field swells and vibrates at its pitch   |
//! | Snare or clap  | The crust cracks and sprays plasma                    |
//! | Hats           | Glints in the disk around the star                    |
//! | Downbeat       | The beams flare; every other one faces the viewer     |
//! | Build          | Faster spin, infalling matter, a tightening field     |
//! | Drop           | A supernova, then a second pair of beams              |
//!
//! Every hit swells in over a few frames and is scaled by how much energy the
//! music has, so a quiet passage stays calm and a loud one stays readable.
//! The camera never shakes.

// Sample indices are small and the shaders read f32, so these casts cannot
// lose anything that matters.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::LOOKS;
use crate::events::MusicEvents;
use crate::frame::{Frame, SPECTRUM_BINS, WAVEFORM_SAMPLES};
use crate::gpu::{Vec2, Vec3, Vec4};
use crate::hits::{Hits, Random, SPENT};
use crate::levels::{ease, envelope, smoothstep};
use crate::music::{Moment, Palette};

pub const KICKS: usize = 6;
pub const SNARES: usize = 3;
pub const HATS: usize = 4;

/// Spins per second without a beat grid.
const FREE_SPIN: f32 = 0.065;
/// Bars per half turn, so a beam faces the viewer every other downbeat.
const BARS_PER_HALF_TURN: usize = 2;
/// How much faster the star spins at the height of a build.
const BUILD_SPIN: f32 = 2.0;
/// Seconds the drop's light takes to swell in.
const DROP_RISE: f32 = 0.15;
/// Seconds a change of look takes, as on the page.
const CHANGE_SECONDS: f32 = 1.2;
/// The latest drop is this old at most, as far as the shaders know.
const OLDEST_DROP: f32 = 60.0;
/// Where the camera sits for one look.
#[derive(Debug, Clone, Copy)]
struct Pose {
    /// Degrees between the spin axis and the line of sight.
    inclination: f32,
    roll: f32,
    /// Degrees between the magnetic axis and the spin axis.
    obliquity: f32,
}

/// Lighthouse from the side, the disk from above, and a steep magnetar.
const POSES: [Pose; LOOKS] = [
    Pose {
        inclination: 62.0,
        roll: -17.0,
        obliquity: 74.0,
    },
    Pose {
        inclination: 20.0,
        roll: 12.0,
        obliquity: 86.0,
    },
    Pose {
        inclination: 64.0,
        roll: 34.0,
        obliquity: 52.0,
    },
];

fn wrap_half(turns: f32) -> f32 {
    turns - (turns * 2.0).round() / 2.0
}

/// The playhead's place on the beat grid.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Grid {
    bar: usize,
    /// 0 at the downbeat to just under 1 at the next.
    phase: f32,
    seconds: f32,
}

/// The camera's own drift around its pose.
#[derive(Debug, Clone, Copy, Default)]
struct Lean {
    inclination: f32,
    roll: f32,
    obliquity: f32,
}

/// Everything the shaders need to know about this moment. Values that depend
/// only on a hit's age are worked out here once per frame; the shaders would
/// otherwise repeat them for every particle.
#[derive(Debug, Clone)]
pub struct Motion {
    pub time: f32,
    /// Weights of the three looks, adding up to 1.
    pub variants: Vec3,
    look: usize,
    next_look: usize,
    change: f32,
    /// The weights the change started from.
    from: Vec3,
    /// Age, strength, and seed of the last drop.
    pub drop: Vec3,
    /// Per kick: ring radius, brightness (0 when spent), ripple, and width.
    pub rings: [Vec4; KICKS],
    /// Per kick, its waveform from 0 to 1, so every ring has its own shape.
    pub shapes: [[f32; WAVEFORM_SAMPLES]; KICKS],
    /// Counts each time a kick's waveform is stored, so the GPU copies only
    /// the new ones.
    pub shape_versions: [u32; KICKS],
    /// Per snare: seed, how far its plasma has flown, and brightness.
    pub shards: [Vec4; SNARES],
    /// Per hat: seed and brightness, 0 once it has faded.
    pub glints: [Vec4; HATS],
    /// The latest kick's age and how brightly it lights the star.
    pub kick: Vec2,
    /// How hard the crust is cracking.
    pub quake: f32,
    /// 0 in a quiet passage to 1 with the whole track playing loud. It scales
    /// every hit and the steady glow, and follows the music slowly so it never
    /// pumps on a single beat.
    pub energy: f32,
    /// Unit axes in view space: x right, y up, z toward the viewer.
    pub spin_axis: Vec3,
    pub magnetic_axis: Vec3,
    /// The equator's direction facing the viewer, where spin phase 0 points.
    pub facing: Vec3,
    /// Rotation of the star, in turns, from 0 to 1.
    pub turns: f32,
    /// Rotation of the matter around it, which lags behind.
    pub disk_turns: f32,
    pub zoom: f32,
    /// Downbeat flare, its age, and the swell and phase of the bass strings.
    pub flare: f32,
    pub flare_age: f32,
    pub swell: f32,
    pub bass_phase: f32,
    pub bass_lobes: f32,
    /// Distance matter has fallen during a build; only ever increases.
    pub infall: f32,
    pub drive: f32,
    pub tension: f32,
    pub mids: f32,
    /// The map's vocal level, eased, 0 without a map.
    pub vocal: f32,
    /// Each band of the spectrum, smoothed.
    pub spectrum: [f32; SPECTRUM_BINS],
    pub primary: Vec3,
    pub secondary: Vec3,
    kicks: Hits<KICKS>,
    snares: Hits<SNARES>,
    hats: Hits<HATS>,
    spin_rate: f32,
    flare_push: f32,
    /// The last bar length the grid gave, kept while the grid is lost.
    bar_seconds: Option<f32>,
    lean: Lean,
    lean_target: Lean,
    random: Random,
}

impl Default for Motion {
    fn default() -> Self {
        let palette = Palette::default();
        Self {
            time: 0.0,
            variants: Vec3::X,
            look: 0,
            next_look: 0,
            change: 0.0,
            from: Vec3::X,
            drop: Vec3::new(SPENT, 0.0, 0.0),
            rings: [Vec4::ZERO; KICKS],
            shapes: [[0.5; WAVEFORM_SAMPLES]; KICKS],
            shape_versions: [0; KICKS],
            shards: [Vec4::ZERO; SNARES],
            glints: [Vec4::ZERO; HATS],
            kick: Vec2::new(SPENT, 0.0),
            quake: 0.0,
            energy: 0.0,
            spin_axis: Vec3::Y,
            magnetic_axis: Vec3::Y,
            facing: Vec3::Z,
            turns: 0.0,
            disk_turns: 0.0,
            zoom: 1.0,
            flare: 0.0,
            flare_age: SPENT,
            swell: 0.0,
            bass_phase: 0.0,
            bass_lobes: 3.0,
            infall: 0.0,
            drive: 0.0,
            tension: 0.0,
            mids: 0.0,
            vocal: 0.0,
            spectrum: [0.0; SPECTRUM_BINS],
            primary: palette.primary,
            secondary: palette.secondary,
            kicks: Hits::new(),
            snares: Hits::new(),
            hats: Hits::new(),
            spin_rate: FREE_SPIN,
            flare_push: 0.0,
            bar_seconds: None,
            lean: Lean::default(),
            lean_target: Lean::default(),
            random: Random::default(),
        }
    }
}

impl Motion {
    /// Glides to look `look` from whatever shows now, with the camera at a new
    /// angle near the look's own so that a return differs, or jumps straight
    /// to its own angle.
    pub fn set_look(&mut self, look: usize, jump: bool) {
        let look = look % LOOKS;
        if jump {
            self.look = look;
            self.change = 1.0;
        } else {
            if look != self.next_look {
                self.look = self.next_look;
                self.change = 0.0;
                self.from = self.variants;
            }
            self.reseed();
        }
        self.next_look = look;
        self.blend_looks(0.0);
    }

    /// Picks a new camera angle near the current look's own.
    pub fn reseed(&mut self) {
        self.lean_target = Lean {
            inclination: self.random.between(-9.0, 9.0),
            roll: self.random.between(-12.0, 12.0),
            obliquity: self.random.between(-8.0, 8.0),
        };
    }

    fn blend_looks(&mut self, dt: f32) {
        if self.next_look != self.look {
            self.change = (self.change + dt / CHANGE_SECONDS).min(1.0);
            if self.change >= 1.0 {
                self.look = self.next_look;
            }
        }
        let blend = smoothstep(0.0, 1.0, self.change);
        if self.next_look == self.look {
            self.variants = Vec3::ZERO;
            self.variants[self.look] = 1.0;
        } else {
            self.variants = self.from * (1.0 - blend);
            self.variants[self.next_look] += blend;
        }
    }

    /// Which look is showing, and which it is heading for.
    pub const fn looks(&self) -> [usize; 2] {
        [self.look, self.next_look]
    }

    /// Whether any snare's plasma still shows.
    pub fn quaking(&self) -> bool {
        self.shards.iter().any(|shard| shard.z > 0.002)
    }

    /// Whether the drop's shell still shows.
    pub fn exploding(&self) -> bool {
        self.drop.y > 0.01 && self.drop.x < 20.0
    }

    /// Starts over, as the page's scene did each time it was shown (and
    /// `reset` in `pulsarMotion.ts`): no hits, drop, flare, bass swell, or
    /// kick left, and the energy starts again. The shared events and levels
    /// are not Pulsar's to reset.
    pub fn show(&mut self) {
        self.kicks = Hits::new();
        self.snares = Hits::new();
        self.hats = Hits::new();
        self.drop = Vec3::new(SPENT, 0.0, 0.0);
        self.flare = 0.0;
        self.flare_push = 0.0;
        self.flare_age = SPENT;
        self.swell = 0.0;
        self.energy = 0.0;
        self.kick = Vec2::new(SPENT, 0.0);
        self.glints = [Vec4::ZERO; HATS];
        self.publish();
    }

    pub fn update(&mut self, dt: f32, moment: &Moment) {
        let Moment {
            frame,
            beat,
            events,
            levels,
        } = *moment;
        self.time += dt;
        self.blend_looks(dt);
        self.listen(dt, moment);
        self.hit(dt, events, frame);

        let energy = (levels.loudness * 0.4 + events.drive * 0.6).clamp(0.0, 1.0);
        let seconds = if energy > self.energy { 0.5 } else { 1.2 };
        self.energy = ease(self.energy, energy, seconds, dt);

        // The drop's size settles just after it lands, so follow it live.
        if events.dropped {
            self.drop.z = self.random.next() * 100.0;
            self.reseed();
        }
        self.drop.x = events.drop_age.min(OLDEST_DROP);
        // The drop swells in over a few frames rather than switching on.
        self.drop.y = events.drop_strength * smoothstep(0.0, DROP_RISE, events.drop_age);

        self.flare_age = (self.flare_age + dt).min(SPENT);
        if events.downbeat {
            self.flare_age = 0.0;
            // Downbeats keep marking the bar in a breakdown, only more softly.
            self.flare_push = 0.25 + events.drive * 0.6;
        }
        self.flare_push *= (-dt / 0.5).exp();
        self.flare = ease(self.flare, self.flare_push, 0.07, dt);

        let bass = levels.bass * (0.3 + events.drive * 0.7);
        let seconds = if bass > self.swell { 0.06 } else { 0.26 };
        self.swell = ease(self.swell, bass, seconds, dt);
        self.bass_lobes = ease(self.bass_lobes, 2.0 + events.bass_pitch * 7.0, 0.2, dt);
        self.bass_phase = (self.bass_phase + dt * (6.0 + events.bass_pitch * 10.0))
            .rem_euclid(std::f32::consts::TAU);
        self.infall += dt * (0.25 + events.tension * 1.5);

        // The bar's length lasts through gaps in the grid, as on the page.
        if let Some(seconds) = beat.bar_seconds {
            self.bar_seconds = Some(seconds);
        }
        let grid = match (beat.phase, self.bar_seconds) {
            (Some(phase), Some(seconds)) => Some(Grid {
                bar: beat.bar.unwrap_or(1).max(1),
                phase,
                seconds,
            }),
            _ => None,
        };
        self.spin(dt, grid, events.tension);

        // Push in through a build, then throw the camera back on the drop.
        let recoil = self.drop.y * (-self.drop.x / 1.1).exp() * (1.0 - (-self.drop.x / 0.05).exp());
        let zoom = 1.0 + events.tension * 0.42 - recoil * 0.34;
        let seconds = if events.drop_age < 0.5 { 0.14 } else { 0.3 };
        self.zoom = ease(self.zoom, zoom, seconds, dt);

        self.aim(dt);
        self.publish();
    }

    /// Follows the levels, the spectrum, and the section's colors.
    fn listen(&mut self, dt: f32, moment: &Moment) {
        let Moment {
            frame,
            beat,
            events,
            levels,
        } = *moment;
        self.drive = events.drive;
        self.tension = events.tension;
        self.mids = levels.mids;
        self.vocal = beat.music.vocal;
        // As the page's `damp` in `engine.ts`: quick to rise, slower to fall.
        for (smooth, &level) in self.spectrum.iter_mut().zip(&frame.spectrum) {
            let level = if frame.playing { level } else { 0.0 };
            let seconds = if level > *smooth { 0.032 } else { 0.14 };
            *smooth = ease(*smooth, level, seconds, dt).clamp(0.0, 1.0);
        }
        // The colors already glide and lean toward the next section.
        self.primary = beat.music.palette.primary;
        self.secondary = beat.music.palette.secondary;
    }

    /// Stores new drum hits.
    fn hit(&mut self, dt: f32, events: &MusicEvents, frame: &Frame) {
        self.kicks.age(dt);
        self.snares.age(dt);
        self.hats.age(dt);
        if events.kick.hit {
            let slot = self.kicks.add(events.kick.strength, 0.0);
            self.shapes[slot] = shape(&frame.waveform);
            self.shape_versions[slot] = self.shape_versions[slot].wrapping_add(1);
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

    /// Half a turn every two bars, so one of the two beams faces the viewer on
    /// every other downbeat. Most of the picture turns with the star, so it
    /// reads as the whole view turning: keep it slow. A build spins the star
    /// up to three times as fast, off the grid; once the tension goes, it
    /// eases back into step.
    fn spin(&mut self, dt: f32, grid: Option<Grid>, tension: f32) {
        let base = grid.map_or(FREE_SPIN, |grid| {
            0.5 / (grid.seconds * BARS_PER_HALF_TURN as f32)
        });
        let rate = base * (1.0 + tension * tension * BUILD_SPIN);
        self.spin_rate += (rate - self.spin_rate) * (1.0 - (-dt / 0.8).exp());
        self.turns += self.spin_rate * dt;
        self.disk_turns += self.spin_rate * dt * 0.3;
        if let Some(grid) = grid {
            let bar = (grid.bar - 1) % BARS_PER_HALF_TURN;
            let error =
                wrap_half((bar as f32 + grid.phase) / (2 * BARS_PER_HALF_TURN) as f32 - self.turns);
            let pull = 1.5 * (1.0 - tension * 3.0).max(0.0);
            self.turns += error * (1.0 - (-dt * pull).exp());
        }
        self.turns = self.turns.rem_euclid(1.0);
    }

    fn aim(&mut self, dt: f32) {
        let blend = 1.0 - (-dt / 2.5).exp();
        let weights = self.variants.to_array();
        let lean = &mut self.lean;
        let target = self.lean_target;
        lean.inclination += (target.inclination - lean.inclination) * blend;
        lean.roll += (target.roll - lean.roll) * blend;
        lean.obliquity += (target.obliquity - lean.obliquity) * blend;
        let pose = |part: fn(&Pose) -> f32| -> f32 {
            weights.iter().zip(&POSES).map(|(w, p)| w * part(p)).sum()
        };
        // Past about 70 degrees the disk is too thin to show its rings.
        let inclination =
            (pose(|p| p.inclination) + lean.inclination + (self.time * 0.11).sin() * 4.0)
                .to_radians()
                .min(70_f32.to_radians());
        let roll = (pose(|p| p.roll) + lean.roll + (self.time * 0.05).sin() * 5.0).to_radians();
        let obliquity = (pose(|p| p.obliquity) + lean.obliquity).to_radians();

        self.spin_axis = Vec3::new(
            -roll.sin() * inclination.sin(),
            roll.cos() * inclination.sin(),
            inclination.cos(),
        );
        self.facing = (Vec3::Z - self.spin_axis * self.spin_axis.z).normalize();
        let side = self.spin_axis.cross(self.facing);
        let phase = self.turns * std::f32::consts::TAU;
        self.magnetic_axis = self.spin_axis * obliquity.cos()
            + self.facing * (obliquity.sin() * phase.cos())
            + side * (obliquity.sin() * phase.sin());
    }

    fn publish(&mut self) {
        // Quiet passages still show every hit, only softly.
        let scale = 0.3 + self.energy * 0.7;
        self.kick = Vec2::new(SPENT, 0.0);
        for (ring, kick) in self.rings.iter_mut().zip(&self.kicks.slots) {
            let (age, strength) = (kick.age, kick.strength);
            let fade = smoothstep(1.5, 2.0, age);
            *ring = Vec4::new(
                0.05 + age * (0.5 + strength * 0.2),
                strength * scale * envelope(age, 0.07, 0.5) * (1.0 - fade),
                0.026 * strength * smoothstep(0.0, 0.25, age),
                envelope(age, 0.05, 0.33),
            );
            if age < self.kick.x {
                self.kick = Vec2::new(age, strength * scale);
            }
        }
        self.quake = 0.0;
        for (shard, snare) in self.shards.iter_mut().zip(&self.snares.slots) {
            let age = snare.age;
            self.quake += snare.strength * scale * envelope(age, 0.04, 0.15);
            *shard = Vec4::new(
                snare.seed,
                1.0 - (-age * 2.3).exp(),
                snare.strength
                    * scale
                    * envelope(age, 0.07, 0.25)
                    * (1.0 - smoothstep(0.8, 1.2, age)),
                0.0,
            );
        }
        for (glint, hat) in self.glints.iter_mut().zip(&self.hats.slots) {
            let level = hat.strength * scale * envelope(hat.age, 0.06, 0.14);
            *glint = Vec4::new(
                (hat.seed * 37.0).floor(),
                if level > 0.01 { level } else { 0.0 },
                0.0,
                0.0,
            );
        }
    }
}

/// A kick's waveform, smoothed and scaled to its own peak, from 0 to 1 as the
/// page stores it in bytes.
fn shape(waveform: &[f32; WAVEFORM_SAMPLES]) -> [f32; WAVEFORM_SAMPLES] {
    let at = |i: isize| {
        let sample = waveform[i.clamp(0, WAVEFORM_SAMPLES as isize - 1) as usize];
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
mod tests {
    use super::*;
    use crate::frame::BeatState;
    use crate::levels::Levels;

    const DT: f32 = 1.0 / 60.0;
    const BAR: f32 = 1.875;

    struct Setup {
        motion: Motion,
        events: MusicEvents,
        levels: Levels,
        frame: Frame,
        beat: BeatState,
        /// Whether `play_bars` gives a grid, and whether it leaves the bar's
        /// length out of it.
        grid: bool,
        hide_length: bool,
    }

    impl Setup {
        fn new() -> Self {
            Self {
                motion: Motion::default(),
                events: MusicEvents::default(),
                levels: Levels::default(),
                frame: Frame::default(),
                beat: BeatState::default(),
                grid: true,
                hide_length: false,
            }
        }

        fn step(&mut self, count: usize) {
            for _ in 0..count {
                let moment = Moment {
                    frame: &self.frame,
                    beat: &self.beat,
                    events: &self.events,
                    levels: &self.levels,
                };
                self.motion.update(DT, &moment);
            }
        }

        /// One frame with a kick of `strength`.
        fn kick(&mut self, strength: f32) {
            self.events.kick.hit = true;
            self.events.kick.strength = strength;
            self.step(1);
            self.events.kick.hit = false;
        }

        /// Plays on with a perfect grid whose bar 1 starts at 0 s, until
        /// `until` seconds.
        fn play_bars(&mut self, position: &mut f32, until: f32) {
            while *position < until {
                if self.grid {
                    self.beat.bar = Some((*position / BAR).floor() as usize + 1);
                    self.beat.phase = Some(*position / BAR % 1.0);
                    self.beat.bar_seconds = (!self.hide_length).then_some(BAR);
                } else {
                    self.beat = BeatState::default();
                }
                self.step(1);
                *position += DT;
            }
        }
    }

    #[test]
    fn sends_each_kick_across_the_disk_as_its_own_wave_then_lets_it_go() {
        let mut s = Setup::new();
        s.levels.loudness = 1.0;
        s.events.drive = 1.0;
        s.step(300);
        s.kick(1.0);
        let radius = s.motion.rings[0].x;
        assert_eq!(s.motion.rings[1].y, 0.0);
        s.step(4);
        assert!(s.motion.rings[0].y > 0.75);
        s.step(30);
        assert!(s.motion.rings[0].x > radius + 0.2);
        s.step(120);
        assert_eq!(s.motion.rings[0].y, 0.0);
    }

    #[test]
    fn stores_each_kicks_waveform_scaled_to_its_peak() {
        let mut s = Setup::new();
        s.frame.waveform = std::array::from_fn(|i| 0.1 * (i as f32 * 0.2).sin());
        s.kick(1.0);
        let high = s.motion.shapes[0].iter().copied().fold(0.0, f32::max);
        let low = s.motion.shapes[0].iter().copied().fold(1.0, f32::min);
        assert!(high > 0.97 && low < 0.03, "{low} to {high}");
        assert!(s.motion.shapes[1].iter().all(|&v| (v - 0.5).abs() < 1e-6));
        s.frame.waveform = [-0.4; WAVEFORM_SAMPLES];
        s.kick(1.0);
        assert!(s.motion.shapes[1].iter().all(|&v| v < 0.01));
        assert!(
            s.motion.shapes[0][10] > 0.5,
            "the first kick keeps its shape"
        );
    }

    #[test]
    fn keeps_claps_and_hats_out_of_the_kick_rings() {
        let mut s = Setup::new();
        s.levels.loudness = 1.0;
        s.events.drive = 1.0;
        s.step(300);
        s.events.snare.hit = true;
        s.events.snare.strength = 1.0;
        s.events.hat.hit = true;
        s.events.hat.strength = 1.0;
        s.step(1);
        s.events.snare.hit = false;
        s.events.hat.hit = false;
        s.step(5);
        assert_eq!(s.motion.shards.iter().filter(|s| s.z > 0.5).count(), 1);
        assert_eq!(s.motion.glints.iter().filter(|g| g.y > 0.5).count(), 1);
        assert!(s.motion.rings.iter().all(|ring| ring.y == 0.0));
        assert!(s.motion.quake > 0.5);
    }

    #[test]
    fn fades_plasma_and_glints_to_nothing_so_the_shaders_can_skip_them() {
        let mut s = Setup::new();
        s.events.snare.hit = true;
        s.events.snare.strength = 1.0;
        s.events.hat.hit = true;
        s.events.hat.strength = 1.0;
        s.step(1);
        s.events.snare.hit = false;
        s.events.hat.hit = false;
        s.step(30);
        assert!(s.motion.shards[0].y > 0.5);
        assert!(s.motion.quaking());
        s.step(120);
        assert!(s.motion.shards.iter().all(|shard| shard.z == 0.0));
        assert!(s.motion.glints.iter().all(|glint| glint.y == 0.0));
        assert!(!s.motion.quaking());
    }

    #[test]
    fn swells_hits_in_over_several_frames_and_keeps_them_soft_when_quiet() {
        let light = |loud: bool| {
            let mut s = Setup::new();
            s.levels.loudness = if loud { 1.0 } else { 0.2 };
            s.events.drive = if loud { 1.0 } else { 0.0 };
            s.step(300);
            s.events.snare.hit = true;
            s.events.snare.strength = 1.0;
            s.events.hat.hit = true;
            s.events.hat.strength = 1.0;
            s.events.downbeat = true;
            s.kick(1.0);
            s.events.snare.hit = false;
            s.events.hat.hit = false;
            s.events.downbeat = false;
            let now = |m: &Motion| {
                [
                    m.rings[0].y,
                    m.shards[0].z,
                    m.glints[0].y,
                    m.kick.y,
                    m.flare,
                ]
            };
            let mut last = now(&s.motion);
            assert!(last[..3].iter().all(|&v| v < 0.3), "{last:?}");
            let mut peak: f32 = 0.0;
            for _ in 0..90 {
                s.step(1);
                let next = now(&s.motion);
                for (a, b) in last.iter().zip(&next) {
                    assert!((a - b).abs() < 0.4, "{last:?} to {next:?}");
                }
                peak = peak.max(next[0]);
                last = next;
            }
            peak
        };
        let quiet = light(false);
        let loud = light(true);
        assert!(quiet < loud * 0.5, "{quiet} vs {loud}");
        assert!(quiet > 0.1);
    }

    #[test]
    fn keeps_the_last_bar_length_and_spins_freely_off_the_grid() {
        let mut s = Setup::new();
        s.frame.playing = true;
        let mut position = 0.7;
        s.play_bars(&mut position, 4.0);
        // Turns per second over `seconds` more of music.
        let mut run = |s: &mut Setup, seconds: f32| {
            let before = s.motion.turns;
            let until = position + seconds;
            s.play_bars(&mut position, until);
            (s.motion.turns - before).rem_euclid(1.0) / seconds
        };
        // A phase without a length uses the last one the grid gave.
        s.hide_length = true;
        run(&mut s, 10.0);
        let kept = run(&mut s, 4.0);
        assert!((kept - 0.25 / BAR).abs() < 0.02, "{kept}");
        // Without a phase the star spins at its free rate.
        s.grid = false;
        run(&mut s, 10.0);
        let free = run(&mut s, 4.0);
        assert!((free - FREE_SPIN).abs() < 0.01, "{free}");
    }

    #[test]
    fn starts_over_when_shown_again() {
        let mut s = Setup::new();
        s.levels.loudness = 1.0;
        s.events.drive = 1.0;
        s.step(300);
        s.events.snare.hit = true;
        s.events.snare.strength = 1.0;
        s.events.hat.hit = true;
        s.events.hat.strength = 1.0;
        s.kick(1.0);
        s.events.snare.hit = false;
        s.events.hat.hit = false;
        s.step(5);
        assert!(s.motion.quaking() && s.motion.rings[0].y > 0.5);
        s.motion.show();
        assert!(!s.motion.quaking());
        assert!(s.motion.rings.iter().all(|ring| ring.y == 0.0));
        assert!(s.motion.glints.iter().all(|glint| glint.y == 0.0));
        assert_eq!(s.motion.swell, 0.0);
        assert_eq!(s.motion.energy, 0.0);
        assert_eq!(s.motion.kick.y, 0.0);
        // The shared events are left alone.
        assert!(s.events.drive > 0.5);
    }

    #[test]
    fn takes_its_colors_and_voice_from_the_music_state() {
        let mut s = Setup::new();
        s.beat.music.vocal = 0.7;
        s.beat.music.palette = Palette::of(overtone_model::SectionKind::Drop);
        s.step(1);
        assert_eq!(s.motion.vocal, 0.7);
        assert_eq!(s.motion.primary, s.beat.music.palette.primary);
        assert_eq!(s.motion.secondary, s.beat.music.palette.secondary);
    }

    #[test]
    fn smooths_the_spectrum_quickly_up_and_slowly_down() {
        let mut s = Setup::new();
        s.frame.playing = true;
        s.frame.spectrum = [1.0; SPECTRUM_BINS];
        s.step(6);
        assert!(s.motion.spectrum[0] > 0.9, "{}", s.motion.spectrum[0]);
        s.frame.spectrum = [0.0; SPECTRUM_BINS];
        s.step(6);
        assert!(s.motion.spectrum[0] > 0.3, "{}", s.motion.spectrum[0]);
        s.step(60);
        assert!(s.motion.spectrum[0] < 0.01);
    }

    #[test]
    fn keeps_the_star_turning_within_one_turn() {
        let mut s = Setup::new();
        s.step(60 * 60);
        assert!((0.0..1.0).contains(&s.motion.turns));
    }

    #[test]
    fn turns_a_beam_toward_the_viewer_on_every_other_downbeat() {
        let mut s = Setup::new();
        s.frame.playing = true;
        let mut position = 0.7;
        s.play_bars(&mut position, BAR * 7.5);
        let mut facing = Vec::new();
        while position < BAR * 12.5 {
            let until = position + DT;
            s.play_bars(&mut position, until);
            facing.push(((s.motion.turns * 2.0) % 1.0).abs());
        }
        // Half a turn every two bars: the phase wraps on every other downbeat.
        let wraps: Vec<usize> = (1..facing.len())
            .filter(|&i| facing[i] < facing[i - 1] - 0.5)
            .collect();
        let two_bars = BAR * 2.0 / DT;
        assert_eq!(wraps.len(), 3, "{wraps:?}");
        for pair in wraps.windows(2) {
            assert!(((pair[1] - pair[0]) as f32 - two_bars).abs() < 3.0);
        }
    }

    #[test]
    fn starts_with_a_beam_facing_the_viewer() {
        let mut s = Setup::new();
        s.step(1);
        assert!(
            s.motion.magnetic_axis.z > 0.95,
            "{}",
            s.motion.magnetic_axis
        );
    }

    #[test]
    fn spins_faster_and_pushes_in_as_tension_builds() {
        let mut calm = Setup::new();
        let mut tense = Setup::new();
        tense.events.tension = 1.0;
        calm.step(120);
        tense.step(120);
        assert!(tense.motion.turns > calm.motion.turns * 1.5);
        assert!(tense.motion.zoom > calm.motion.zoom + 0.3);
        assert!(tense.motion.disk_turns > calm.motion.disk_turns * 1.5);
        assert!(tense.motion.infall > calm.motion.infall * 3.0);
    }

    #[test]
    fn spins_slowly_and_at_most_three_times_as_fast_in_a_build() {
        for tension in [0.0, 1.0] {
            let mut s = Setup::new();
            s.frame.playing = true;
            s.events.tension = tension;
            let mut position = 0.7;
            s.play_bars(&mut position, 10.0);
            let before = s.motion.turns;
            s.play_bars(&mut position, 11.0);
            let per_second = s.motion.turns - before;
            let limit = if tension > 0.0 { 3.05 } else { 1.05 } * (0.25 / BAR);
            assert!(per_second.abs() < limit, "{per_second} against {limit}");
        }
    }

    #[test]
    fn throws_the_camera_back_on_a_drop_and_picks_a_new_angle() {
        let mut s = Setup::new();
        s.step(60);
        let before = s.motion.spin_axis;
        s.events.dropped = true;
        s.events.drop_age = 0.0;
        s.events.drop_strength = 1.0;
        s.step(1);
        s.events.dropped = false;
        for _ in 0..20 {
            s.events.drop_age += DT;
            s.step(1);
        }
        assert!(s.motion.zoom < 0.85, "{}", s.motion.zoom);
        assert!(s.motion.exploding());
        assert!((s.motion.drop.y - 1.0).abs() < 1e-5);
        s.step(240);
        assert!(s.motion.spin_axis.distance(before) > 0.05);
    }

    #[test]
    fn keeps_its_axes_unit_length_and_its_disk_visible_in_every_look() {
        let mut s = Setup::new();
        s.motion.reseed();
        for look in [0, 1, 2, 0] {
            s.motion.set_look(look, false);
            for _ in 0..600 {
                s.step(1);
                for axis in [s.motion.spin_axis, s.motion.magnetic_axis, s.motion.facing] {
                    assert!((axis.length() - 1.0).abs() < 1e-4);
                }
                assert!(s.motion.spin_axis.z > 0.3);
                assert!((s.motion.variants.element_sum() - 1.0).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn changes_look_smoothly_or_jumps() {
        let mut s = Setup::new();
        s.motion.set_look(2, false);
        let mut last = s.motion.variants;
        for _ in 0..90 {
            s.step(1);
            assert!(s.motion.variants.distance(last) < 0.1);
            last = s.motion.variants;
        }
        assert_eq!(s.motion.variants, Vec3::Z);
        s.motion.set_look(1, true);
        assert_eq!(s.motion.variants, Vec3::Y);
    }

    #[test]
    fn a_look_picked_during_a_change_starts_from_what_shows() {
        let mut s = Setup::new();
        let moved = |a: Vec3, b: Vec3| a.distance(b);
        s.motion.set_look(1, false);
        for _ in 0..18 {
            s.step(1);
        }
        let before = s.motion.variants;
        assert!(before[0] > 0.5 && before[1] > 0.05);
        // The same look again carries on with the change.
        s.motion.set_look(1, false);
        assert_eq!(s.motion.variants, before);
        s.motion.set_look(2, false);
        assert_eq!(s.motion.variants, before);
        let mut last = before;
        for _ in 0..90 {
            s.step(1);
            let v = s.motion.variants;
            assert!((v.element_sum() - 1.0).abs() < 1e-5);
            assert!(moved(v, last) < 0.05);
            last = v;
        }
        assert_eq!(last, Vec3::Z);
    }
}
