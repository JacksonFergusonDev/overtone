//! Moves the Black Hole scene: each musical event drives its own part. A port
//! of the page's former `blackHoleMotion.ts`.
//!
//! | Music          | Black Hole                                              |
//! | -------------- | ------------------------------------------------------- |
//! | Kick           | A shock crossing the disk, shaped by its waveform       |
//! | Bass           | The gas thickens, glows, and ripples at its pitch       |
//! | Snare or clap  | A flare: loops of plasma arcing off the disk            |
//! | Hats           | Sparks in the gas                                       |
//! | Downbeat       | Knots of light fired up both jets                       |
//! | Build          | The disk drains inward and the light goes out           |
//! | Drop           | It reignites from the inside out and throws off a shell |
//!
//! The hole stays centered and nothing shakes: the camera only ever glides.

// Sample indices are small and the shaders read f32, so these casts cannot
// lose anything that matters.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use overtone_model::SectionKind;

use super::LOOKS;
use crate::events::MusicEvents;
use crate::frame::{Frame, SPECTRUM_BINS, WAVEFORM_SAMPLES};
use crate::gpu::{Vec3, Vec4};
use crate::hits::{Hits, Random, SPENT};
use crate::levels::{Levels, ease, envelope, smoothstep};
use crate::music::linear;

pub const KICKS: usize = 6;
pub const SNARES: usize = 3;
pub const HATS: usize = 4;
/// Where rings start, how far they are followed, and how fast they travel.
pub const RING_START: f32 = 5.0;
pub const RING_SPAN: f32 = 20.0;
const RING_SPEED: f32 = 18.0;
/// Points along the disk at which the traveling bass is worked out.
pub const RING_CELLS: usize = 128;
/// Kicks closer than this share a ring, so rings never blur together.
const RING_GAP: f32 = 0.2;
/// Bass ripples launched per second, from the lowest notes to the highest.
const RIPPLE_RATE: [f64; 2] = [3.6, 6.4];
/// Frames of bass remembered: the trip across the disk at up to 200 fps.
const TRAIL: usize = 256;
/// Seconds a change of look takes, as on the page.
const CHANGE_SECONDS: f32 = 1.2;
/// Seconds the drop's light takes to swell in.
const DROP_RISE: f32 = 0.15;
/// The latest drop is this old at most, as far as the shaders know.
const OLDEST_DROP: f32 = 60.0;

/// Where the camera sits for one look.
#[derive(Debug, Clone, Copy)]
struct Pose {
    /// Degrees above the disk's plane.
    elevation: f32,
    roll: f32,
    zoom: f32,
}

/// Just over the plane, the quasar almost edge-on, and the spiral from above.
const POSES: [Pose; LOOKS] = [
    Pose {
        elevation: 10.0,
        roll: -9.0,
        zoom: 1.0,
    },
    Pose {
        elevation: 5.0,
        roll: 14.0,
        zoom: 1.0,
    },
    Pose {
        elevation: 38.0,
        roll: -24.0,
        zoom: 0.8,
    },
];

/// The page's palette for each kind of section: its primary and secondary
/// colors, which tint the gas a little.
const fn palette(kind: SectionKind) -> [u32; 2] {
    match kind {
        SectionKind::Intro => [0x38_bd_f8, 0x1e_3a_8a],
        SectionKind::Verse => [0x22_d3_ee, 0x63_66_f1],
        SectionKind::Buildup => [0xf5_9e_0b, 0xec_48_99],
        SectionKind::Drop => [0xf4_3f_5e, 0x06_b6_d4],
        SectionKind::Breakdown => [0xa8_55_f7, 0x14_b8_a6],
        SectionKind::Outro => [0x60_a5_fa, 0x33_41_55],
    }
}

/// The camera's own drift around its pose.
#[derive(Debug, Clone, Copy, Default)]
struct Lean {
    elevation: f32,
    roll: f32,
}

/// Everything the shaders need to know about this moment.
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
    /// Per kick: wave radius, brightness (0 when spent), height, and youth.
    pub waves: [Vec4; KICKS],
    /// Per kick, its waveform from 0 to 1, so every ring has its own shape.
    pub shapes: [[f32; WAVEFORM_SAMPLES]; KICKS],
    /// Per snare: seed, age, and brightness.
    pub flares: [Vec4; SNARES],
    /// Per hat: seed and brightness, 0 once it has faded.
    pub glints: [Vec4; HATS],
    /// The disk's axis in view space: x right, y up, z toward the viewer.
    pub axis: Vec3,
    /// How far the gas has turned, in radians at the disk's inner edge.
    pub flow: f32,
    /// Distance matter has fallen; only ever increases.
    pub infall: f32,
    pub zoom: f32,
    pub swell: f32,
    /// Bass along the disk, from its inner edge out: level, then level times
    /// the ripple. The center sets it and it only ever travels outward, so a
    /// change of note can't squeeze ripples that have already left back
    /// toward the hole.
    pub rings: [f32; RING_CELLS * 2],
    /// Downbeat knots in the jets, easing toward `jet_push`.
    pub jet: f32,
    jet_push: f32,
    pub jet_age: f32,
    /// 1 when a build has drained the disk of light.
    pub drain: f32,
    pub drive: f32,
    pub tension: f32,
    pub mids: f32,
    /// Each band of the spectrum, smoothed.
    pub spectrum: [f32; SPECTRUM_BINS],
    pub primary: Vec3,
    pub secondary: Vec3,
    kicks: Hits<KICKS>,
    snares: Hits<SNARES>,
    hats: Hits<HATS>,
    surge: f32,
    /// Kept in double precision, like the page, so hours of play stay exact.
    clock: f64,
    ripple_phase: f64,
    /// Recent bass at the center: time, level, and ripple phase.
    trail: [[f64; 3]; TRAIL],
    trail_end: usize,
    /// Whether each kick has a ring of its own.
    ringed: [bool; KICKS],
    since_ring: f32,
    lean: Lean,
    lean_target: Lean,
    random: Random,
}

impl Default for Motion {
    fn default() -> Self {
        let [primary, secondary] = palette(SectionKind::Verse).map(linear);
        Self {
            time: 0.0,
            variants: Vec3::X,
            look: 0,
            next_look: 0,
            change: 0.0,
            from: Vec3::X,
            drop: Vec3::new(SPENT, 0.0, 0.0),
            waves: [Vec4::ZERO; KICKS],
            shapes: [[0.5; WAVEFORM_SAMPLES]; KICKS],
            flares: [Vec4::ZERO; SNARES],
            glints: [Vec4::ZERO; HATS],
            axis: Vec3::Y,
            flow: 0.0,
            infall: 0.0,
            zoom: 1.0,
            swell: 0.0,
            rings: [0.0; RING_CELLS * 2],
            jet: 0.0,
            jet_push: 0.0,
            jet_age: SPENT,
            drain: 0.0,
            drive: 0.0,
            tension: 0.0,
            mids: 0.0,
            spectrum: [0.0; SPECTRUM_BINS],
            primary,
            secondary,
            kicks: Hits::new(),
            snares: Hits::new(),
            hats: Hits::new(),
            surge: 0.0,
            clock: 0.0,
            ripple_phase: 0.0,
            trail: [[0.0; 3]; TRAIL],
            trail_end: 0,
            ringed: [false; KICKS],
            since_ring: SPENT,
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
    fn reseed(&mut self) {
        self.lean_target = Lean {
            elevation: self.random.between(-4.0, 4.0),
            roll: self.random.between(-12.0, 12.0),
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

    pub fn update(
        &mut self,
        dt: f32,
        events: &MusicEvents,
        levels: &Levels,
        frame: &Frame,
        section: Option<SectionKind>,
    ) {
        self.time += dt;
        self.clock += f64::from(dt);
        self.blend_looks(dt);
        self.listen(dt, events, levels, frame, section);
        let stored = self.hit(dt, events, frame);

        if events.dropped {
            self.drop[2] = self.random.next() * 100.0;
            self.reseed();
        }
        self.drop[0] = events.drop_age.min(OLDEST_DROP);
        // The drop swells in over a few frames rather than switching on.
        self.drop[1] = events.drop_strength * smoothstep(0.0, DROP_RISE, events.drop_age);

        let bass = levels.bass * (0.3 + events.drive * 0.7);
        let seconds = if bass > self.swell { 0.06 } else { 0.28 };
        self.swell = ease(self.swell, bass, seconds, dt);
        let [slow, quick] = RIPPLE_RATE;
        self.ripple_phase += f64::from(dt)
            * std::f64::consts::TAU
            * (slow + f64::from(events.bass_pitch) * (quick - slow));
        self.carry();

        self.jet_age = (self.jet_age + dt).min(SPENT);
        if events.downbeat {
            self.jet_age = 0.0;
            self.jet_push = 0.45 + events.drive * 0.55;
        }
        self.jet_push *= (-dt / 0.6).exp();
        self.jet = ease(self.jet, self.jet_push, 0.07, dt);

        let tension = events.tension;
        // Light drains late in a build, and floods back the moment it breaks.
        let drained = smoothstep(0.15, 0.95, tension);
        let seconds = if drained > self.drain { 0.35 } else { 0.2 };
        self.drain = ease(self.drain, drained, seconds, dt);
        self.since_ring += dt;
        if let Some(slot) = stored {
            self.surge = self.surge.max(events.kick.strength);
            self.ringed[slot] = self.since_ring >= RING_GAP;
            if self.ringed[slot] {
                self.since_ring = 0.0;
            }
        }
        self.surge *= (-dt / 0.16).exp();
        self.flow += dt * (0.55 + events.drive * 0.45 + self.surge * 0.9 + tension * 1.7);
        self.infall += dt * (0.045 + tension * tension * 0.5);

        let recoil =
            self.drop[1] * (-self.drop[0] / 1.6).exp() * (1.0 - (-self.drop[0] / 0.12).exp());
        let base: f32 = self
            .variants
            .to_array()
            .iter()
            .zip(&POSES)
            .map(|(w, p)| w * p.zoom)
            .sum();
        let zoom = base * (1.0 + tension * 0.34 - recoil * 0.22);
        let seconds = if events.drop_age < 1.0 { 0.16 } else { 0.5 };
        self.zoom = ease(self.zoom, zoom, seconds, dt);

        self.aim(dt);
        self.publish();
    }

    /// Follows the levels, the spectrum, and the section's colors.
    fn listen(
        &mut self,
        dt: f32,
        events: &MusicEvents,
        levels: &Levels,
        frame: &Frame,
        section: Option<SectionKind>,
    ) {
        self.drive = events.drive;
        self.tension = events.tension;
        self.mids = levels.mids;
        for (smooth, &level) in self.spectrum.iter_mut().zip(&frame.spectrum) {
            let level = if frame.playing { level } else { 0.0 };
            let seconds = if level > *smooth { 0.05 } else { 0.22 };
            *smooth = ease(*smooth, level, seconds, dt).clamp(0.0, 1.0);
        }
        let [primary, secondary] = palette(section.unwrap_or(SectionKind::Verse)).map(linear);
        let blend = 1.0 - (-dt * 2.4).exp();
        self.primary = self.primary.lerp(primary, blend);
        self.secondary = self.secondary.lerp(secondary, blend);
    }

    /// Stores new drum hits. Returns the slot of a new kick.
    fn hit(&mut self, dt: f32, events: &MusicEvents, frame: &Frame) -> Option<usize> {
        self.kicks.age(dt);
        self.snares.age(dt);
        self.hats.age(dt);
        let mut stored = None;
        if events.kick.hit {
            let slot = self.kicks.add(events.kick.strength, 0.0);
            self.shapes[slot] = shape(&frame.waveform);
            stored = Some(slot);
        }
        if events.snare.hit {
            let seed = self.random.next() * 100.0;
            self.snares.add(events.snare.strength, seed);
        }
        if events.hat.hit {
            let seed = self.random.next() * 100.0;
            self.hats.add(events.hat.strength, seed);
        }
        stored
    }

    fn aim(&mut self, dt: f32) {
        let glide = 1.0 - (-dt / 1.8).exp();
        self.lean.elevation += (self.lean_target.elevation - self.lean.elevation) * glide;
        self.lean.roll += (self.lean_target.roll - self.lean.roll) * glide;
        let pose = |part: fn(&Pose) -> f32| -> f32 {
            self.variants
                .to_array()
                .iter()
                .zip(&POSES)
                .map(|(w, p)| w * part(p))
                .sum()
        };
        let drift = (self.time * 0.13).sin() * 1.6;
        // Exactly edge-on the disk would vanish into a line.
        let elevation = (pose(|p| p.elevation) + self.lean.elevation + drift)
            .max(2.5)
            .to_radians();
        let roll =
            (pose(|p| p.roll) + self.lean.roll + (self.time * 0.09).sin() * 3.0).to_radians();
        self.axis = Vec3::new(
            -roll.sin() * elevation.cos(),
            roll.cos() * elevation.cos(),
            elevation.sin(),
        );
    }

    /// Records the bass at the center and moves the past outward.
    fn carry(&mut self) {
        let end = self.trail_end;
        self.trail[end] = [self.clock, f64::from(self.swell), self.ripple_phase];
        let mut newer = end;
        let mut older = newer;
        self.trail_end = (end + 1) % TRAIL;
        let span = f64::from(RING_SPAN) / f64::from(RING_SPEED);
        for cell in 0..RING_CELLS {
            let left = self.clock - cell as f64 / (RING_CELLS - 1) as f64 * span;
            while self.trail[older][0] > left {
                let next = (older + TRAIL - 1) % TRAIL;
                // Stop where the recording does.
                if next == self.trail_end || self.trail[next][0] >= self.trail[older][0] {
                    break;
                }
                newer = older;
                older = next;
            }
            let (a, b) = (self.trail[older], self.trail[newer]);
            let gap = b[0] - a[0];
            let mix = if gap > 0.0 {
                ((left - a[0]) / gap).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let at = |k: usize| a[k] + (b[k] - a[k]) * mix;
            let level = at(1);
            self.rings[cell * 2] = level as f32;
            self.rings[cell * 2 + 1] = (level * at(2).sin()) as f32;
        }
    }

    fn publish(&mut self) {
        for ((wave, kick), ringed) in self
            .waves
            .iter_mut()
            .zip(&self.kicks.slots)
            .zip(self.ringed)
        {
            let fade = 1.0 - smoothstep(0.9, 1.5, kick.age);
            *wave = Vec4::new(
                // One speed for every ring, so none ever catches another.
                RING_START + kick.age * RING_SPEED,
                if ringed {
                    kick.strength * envelope(kick.age, 0.08, 0.55) * fade
                } else {
                    0.0
                },
                kick.strength * smoothstep(0.0, 0.2, kick.age),
                envelope(kick.age, 0.05, 0.3),
            );
        }
        for (flare, snare) in self.flares.iter_mut().zip(&self.snares.slots) {
            *flare = Vec4::new(
                snare.seed,
                snare.age,
                snare.strength
                    * envelope(snare.age, 0.1, 0.4)
                    * (1.0 - smoothstep(1.0, 1.6, snare.age)),
                0.0,
            );
        }
        for (glint, hat) in self.glints.iter_mut().zip(&self.hats.slots) {
            let level = hat.strength * envelope(hat.age, 0.06, 0.14);
            *glint = Vec4::new(
                (hat.seed * 37.0).floor(),
                if level > 0.01 { level } else { 0.0 },
                0.0,
                0.0,
            );
        }
    }

    /// Whether any flare still shows.
    pub fn flaring(&self) -> bool {
        self.flares.iter().any(|flare| flare[2] > 0.002)
    }

    /// Whether the drop's shell still shows.
    pub fn shell(&self) -> bool {
        self.drop[1] > 0.01 && self.drop[0] < 20.0
    }

    /// Which look is showing, and which it is heading for.
    pub const fn looks(&self) -> [usize; 2] {
        [self.look, self.next_look]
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

    const DT: f32 = 1.0 / 60.0;

    struct Setup {
        motion: Motion,
        events: MusicEvents,
        levels: Levels,
        frame: Frame,
    }

    impl Setup {
        fn new() -> Self {
            Self {
                motion: Motion::default(),
                events: MusicEvents::default(),
                levels: Levels::default(),
                frame: Frame::default(),
            }
        }

        fn step(&mut self, count: usize) {
            for _ in 0..count {
                self.motion
                    .update(DT, &self.events, &self.levels, &self.frame, None);
            }
        }

        /// One frame with a kick of `strength`.
        fn kick(&mut self, strength: f32) {
            self.events.kick.hit = true;
            self.events.kick.strength = strength;
            self.step(1);
            self.events.kick.hit = false;
        }
    }

    fn distance(a: Vec3, b: Vec3) -> f32 {
        a.distance(b)
    }

    #[test]
    fn sends_each_kick_across_the_disk_as_its_own_wave_then_lets_it_go() {
        let mut s = Setup::new();
        s.kick(1.0);
        let start = s.motion.waves[0][0];
        assert_eq!(s.motion.waves[1][1], 0.0);
        s.step(5);
        assert!(s.motion.waves[0][1] > 0.75);
        s.step(25);
        assert!(s.motion.waves[0][0] > start + 8.0);
        s.step(90);
        assert_eq!(s.motion.waves[0][1], 0.0);
    }

    #[test]
    fn keeps_rings_apart_with_equal_speeds_and_quick_double_kicks_sharing_one() {
        let mut s = Setup::new();
        s.kick(0.5);
        s.step(6);
        s.kick(1.0);
        assert_eq!(s.motion.waves[1][1], 0.0);
        s.step(18);
        s.kick(1.0);
        let gap = s.motion.waves[0][0] - s.motion.waves[2][0];
        assert!(gap > 5.0, "rings {gap} apart");
        s.step(24);
        assert!((s.motion.waves[0][0] - s.motion.waves[2][0] - gap).abs() < 1e-4);
    }

    #[test]
    fn stores_each_kicks_waveform_scaled_to_its_peak() {
        let mut s = Setup::new();
        s.frame.waveform = std::array::from_fn(|i| 0.1 * (i as f32 * 0.2).sin());
        s.kick(1.0);
        let shape = s.motion.shapes[0];
        let high = shape.iter().copied().fold(0.0, f32::max);
        let low = shape.iter().copied().fold(1.0, f32::min);
        assert!(high > 0.97 && low < 0.03, "{low} to {high}");
        assert!(s.motion.shapes[1].iter().all(|&v| (v - 0.5).abs() < 1e-6));
    }

    #[test]
    fn carries_the_bass_outward_only_even_while_its_note_jumps() {
        let mut s = Setup::new();
        s.events.drive = 1.0;
        s.levels.bass = 1.0;
        s.events.bass_pitch = 0.0;
        s.step(120);
        let mut before = s.motion.rings;
        for i in 0..60 {
            s.events.bass_pitch = if i % 12 < 6 { 1.0 } else { 0.0 };
            s.levels.bass = if i % 20 < 10 { 1.0 } else { 0.3 };
            s.step(1);
            // Everything seen now is what was nearer the hole a frame ago.
            let cells = 18.0 / 60.0 / 20.0 * 127.0;
            for cell in 4..127 {
                let from = cell as f32 - cells;
                let low = from.floor() as usize;
                let old = |k: usize| before[k * 2 + 1];
                let moved = old(low) + (old(low + 1) - old(low)) * (from - low as f32);
                let now = s.motion.rings[cell * 2 + 1];
                assert!((now - moved).abs() < 0.06, "cell {cell}: {now} vs {moved}");
            }
            before = s.motion.rings;
        }
    }

    #[test]
    fn answers_claps_with_flares_and_downbeats_with_the_jets() {
        let mut s = Setup::new();
        s.events.snare.hit = true;
        s.events.snare.strength = 1.0;
        s.step(1);
        s.events.snare.hit = false;
        s.step(6);
        assert_eq!(s.motion.flares.iter().filter(|f| f[2] > 0.5).count(), 1);
        assert!(s.motion.waves.iter().all(|w| w[1] == 0.0));
        assert_eq!(s.motion.jet, 0.0);
        s.events.downbeat = true;
        s.step(1);
        s.events.downbeat = false;
        assert_eq!(s.motion.jet_age, 0.0);
        s.step(8);
        assert!(s.motion.jet > 0.3);
        s.step(120);
        assert!(s.motion.jet < 0.05);
        assert!(s.motion.flares.iter().all(|f| f[2] == 0.0));
        assert!(!s.motion.flaring());
    }

    #[test]
    fn hits_swell_in_and_fade_out_over_several_frames() {
        let mut s = Setup::new();
        s.events.drive = 1.0;
        s.events.snare.hit = true;
        s.events.snare.strength = 1.0;
        s.events.hat.hit = true;
        s.events.hat.strength = 1.0;
        s.events.downbeat = true;
        s.kick(1.0);
        s.events.snare.hit = false;
        s.events.hat.hit = false;
        s.events.downbeat = false;
        let light = |m: &Motion| [m.waves[0][1], m.flares[0][2], m.glints[0][1], m.jet];
        let mut last = light(&s.motion);
        assert!(last.iter().all(|&v| v < 0.3), "{last:?}");
        for _ in 0..120 {
            s.step(1);
            let now = light(&s.motion);
            for (a, b) in last.iter().zip(&now) {
                assert!((a - b).abs() < 0.4, "{last:?} to {now:?}");
            }
            last = now;
        }
    }

    #[test]
    fn hats_spark_briefly() {
        let mut s = Setup::new();
        s.events.hat.hit = true;
        s.events.hat.strength = 1.0;
        s.step(1);
        s.events.hat.hit = false;
        s.step(3);
        assert!(s.motion.glints[0][1] > 0.5);
        s.step(60);
        assert!(s.motion.glints.iter().all(|g| g[1] == 0.0));
    }

    #[test]
    fn drains_the_disk_through_a_build_and_floods_it_on_the_drop() {
        let mut calm = Setup::new();
        let mut tense = Setup::new();
        tense.events.tension = 1.0;
        calm.step(180);
        tense.step(180);
        assert!(tense.motion.drain > 0.95);
        assert!(tense.motion.infall > calm.motion.infall * 5.0);
        assert!(tense.motion.zoom > calm.motion.zoom + 0.25);

        let s = &mut tense;
        s.events.tension = 0.0;
        s.events.dropped = true;
        s.events.drop_age = 0.0;
        s.events.drop_strength = 1.0;
        s.step(1);
        s.events.dropped = false;
        for _ in 0..40 {
            s.events.drop_age += DT;
            s.step(1);
        }
        assert!(s.motion.drain < 0.05);
        assert_eq!(s.motion.drop[1], 1.0);
        assert!(s.motion.shell());
    }

    #[test]
    fn never_twitches_hits_and_drops_only_ever_glide_the_camera() {
        let mut s = Setup::new();
        s.step(60);
        s.events.kick.hit = true;
        s.events.snare.hit = true;
        s.events.kick.strength = 1.0;
        s.events.snare.strength = 1.0;
        s.events.dropped = true;
        s.events.drop_strength = 1.0;
        s.events.drop_age = 0.0;
        let mut before = s.motion.axis;
        for _ in 0..240 {
            let zoom = s.motion.zoom;
            s.step(1);
            s.events.kick.hit = false;
            s.events.snare.hit = false;
            s.events.dropped = false;
            s.events.drop_age += DT;
            assert!(distance(s.motion.axis, before) < 0.003);
            assert!((s.motion.zoom - zoom).abs() < 0.02);
            before = s.motion.axis;
        }
    }

    #[test]
    fn keeps_the_camera_above_the_disk_in_every_look_and_on_the_way() {
        let mut s = Setup::new();
        for look in [1, 2, 0, 2] {
            s.motion.set_look(look, false);
            for _ in 0..40 {
                s.step(15);
                let length = s.motion.axis.length();
                assert!((length - 1.0).abs() < 1e-5);
                assert!(s.motion.axis.z > 0.04);
            }
        }
    }

    #[test]
    fn changes_look_smoothly_and_settles_on_the_new_one() {
        let mut s = Setup::new();
        s.step(10);
        s.motion.set_look(1, false);
        let mut last = s.motion.variants;
        for _ in 0..90 {
            s.step(1);
            let v = s.motion.variants;
            assert!((v.element_sum() - 1.0).abs() < 1e-5);
            assert!(distance(v, last) < 0.05);
            last = v;
        }
        assert_eq!(s.motion.variants, Vec3::Y);
        assert_eq!(s.motion.looks(), [1, 1]);
        s.motion.set_look(2, true);
        assert_eq!(s.motion.variants, Vec3::Z);
    }

    #[test]
    fn follows_the_spectrum_while_playing_and_lets_it_fall_when_paused() {
        let mut s = Setup::new();
        s.frame.playing = true;
        s.frame.spectrum = [0.8; SPECTRUM_BINS];
        s.step(30);
        assert!(s.motion.spectrum.iter().all(|&v| v > 0.75));
        s.frame.playing = false;
        s.step(120);
        assert!(s.motion.spectrum.iter().all(|&v| v < 0.01));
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
