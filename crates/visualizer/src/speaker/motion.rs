//! What moves in Speaker: each driver's cone, the sound each one sends into
//! the room, and the camera. The cones and camera are a port of
//! `speakerMotion.ts`, and its tests are the page's tests.
//!
//! Nothing here touches the GPU. `Field::sample` works out the air the same
//! way `air.wgsl` does, so the tests can check the waves' timing, falloff,
//! and directivity.

use crate::frame::{DECON_BANDS, Frame, SPECTRUM_BINS, WAVEFORM_SAMPLES};
use crate::gpu::{Vec2, Vec3, Vec4};
use crate::levels::{ease, smoothstep};

/// Drivers from the bottom up: subwoofer, woofer, tweeter.
pub const DRIVERS: usize = 3;
/// Positions along each cone's travel that the picture draws it at.
pub const TAPS: usize = 3;
/// The number of looks `set_look` accepts.
pub const LOOKS: usize = 3;

/// The bands each driver plays, like a three-way crossover at 140 Hz and
/// 2.2 kHz: the subwoofer takes the sub band, the woofer the bass and mids,
/// and the tweeter the highs.
const DRIVER_BANDS: [&[usize]; DRIVERS] = [&[0], &[1, 2], &[3]];
/// Farthest each cone moves from rest within one frame, in meters.
pub const DRIVER_TRAVEL: [f32; DRIVERS] = [0.016, 0.0055, 0.0011];
/// Seconds for a reference level to rise toward a louder passage, and to fall.
const REFERENCE_RISE: f32 = 1.5;
const REFERENCE_FALL: f32 = 8.0;
/// A driver's reference never falls below this share of the whole mix's.
const REFERENCE_SHARE: f32 = 0.25;
/// The quietest level treated as sound, so silence doesn't amplify noise.
const REFERENCE_FLOOR: f32 = 0.004;
/// A driver at its own typical level travels to 1 over this many RMS.
const PEAK_RMS: f32 = 3.0;
/// Seconds the eye holds a cone's widest travel after it narrows.
const TRAVEL_HOLD: f32 = 0.07;
/// Seconds over which the time spent at each position is averaged.
const DWELL_SECONDS: f32 = 0.05;
/// Seconds for the cones to settle when playback pauses.
const SETTLE_SECONDS: f32 = 0.12;
/// Seconds for the air in front of the subwoofer to be pushed, and to relax.
const AIR_RISE: f32 = 0.03;
const AIR_FALL: f32 = 0.35;

// ---- The sound in the room ----
//
// Real sound is far too fast and its waves far too long to see: a 50 Hz note
// is 7 m long and crosses a room in a hundredth of a second. The picture
// slows the sound down to `SOUND_SPEED` and gives each driver's sound a
// wavelength that shrinks with its pitch, from about 90 cm for the lowest
// bass to 9 cm for the treble. Every band travels at the same speed, as real
// sound does, so a higher note is a faster, tighter wave. When and how hard
// each wave leaves its driver comes straight from that driver's band.

/// How fast sound crosses the picture, in meters a second.
pub const SOUND_SPEED: f32 = 1.1;
/// Samples a second of each driver's history.
pub const HISTORY_RATE: f32 = 120.0;
/// Samples of history per driver: long enough to cross the room.
pub const HISTORY: usize = 512;
/// The sources of sound: subwoofer, woofer, tweeter, and the port, which
/// breathes with the subwoofer. Centers in meters, as in `common.wgsl`.
pub const SOURCES: usize = 4;
/// Which driver's sound each source plays.
#[cfg(test)]
pub const SOURCE_DRIVER: [usize; SOURCES] = [0, 1, 2, 0];
/// Where each source sits: just inside each driver and at the port's mouth.
const SOURCE_AT: [[f32; 3]; SOURCES] = [
    [0.0, 0.355, 0.18],
    [0.0, 0.69, 0.20],
    [0.0, 0.91, 0.205],
    [0.0, 0.11, 0.21],
];
/// How each source sends sound out: how far its air moves at the source
/// (meters), how much it brightens compressions, how tightly it beams
/// forward, how much it sends backward, and how fast its sound dies away
/// with distance through the air. Low notes spread everywhere, the tweeter
/// beams straight ahead and fades soonest, as real ones do.
const SOURCE_SHAPE: [Shape; SOURCES] = [
    Shape {
        push: 0.05,
        light: 1.0,
        beam: 0.5,
        back: 0.6,
        absorb: 0.0,
    },
    Shape {
        push: 0.03,
        light: 0.85,
        beam: 2.2,
        back: 0.12,
        absorb: 0.12,
    },
    Shape {
        push: 0.014,
        light: 0.9,
        beam: 9.0,
        back: 0.015,
        absorb: 0.45,
    },
    Shape {
        push: 0.035,
        light: 0.6,
        beam: 0.3,
        back: 0.5,
        absorb: 0.0,
    },
];
/// Within this distance of a source the sound doesn't fall off yet; beyond
/// it, its strength falls with distance as a spherical wave's does.
#[cfg(test)]
pub const NEAR_FIELD: f32 = 0.3;
/// Share of the sound the floor sends back up.
pub const FLOOR_ECHO: f32 = 0.45;
/// Seconds for a driver's wave to swell when its band gets louder, and to
/// fade when it gets quieter. A kick leaves as one front, a bass note as a
/// train of them.
const SWELL_SECONDS: f32 = 0.015;
const FADE_SECONDS: [f32; DRIVERS] = [0.12, 0.08, 0.05];
/// A driver this quiet has fallen silent, so its next sound starts with a
/// push: the cone's first move out, and a compression in front of it.
const QUIET: f32 = 0.08;
const ONSET: f32 = 0.25;
/// Largest wave, as a share of the push at a driver's typical level.
const LOUDEST: f32 = 1.5;
/// Each driver's range in Hz, where its pitch is looked for.
const DRIVER_RANGE: [[f32; 2]; DRIVERS] = [[25.0, 140.0], [140.0, 2_200.0], [2_200.0, 16_000.0]];
/// Each driver's pitch before it has heard anything.
const RESTING_PITCH: [f32; DRIVERS] = [55.0, 400.0, 6_000.0];
/// The spectrum's bands run on a log scale from 20 Hz to about this.
const SPECTRUM_TOP: f32 = 24_000.0;
/// A band of the spectrum quieter than this has no pitch to give.
const PITCH_FLOOR: f32 = 0.08;
/// Seconds for a driver's pitch to follow a new note.
const PITCH_SECONDS: f32 = 0.08;
/// The cone's slow move in the picture at full push, in meters, so the
/// drivers visibly breathe with the waves they send.
pub const PUMP: [f32; DRIVERS] = [0.022, 0.009, 0.0028];

#[derive(Debug, Clone, Copy)]
struct Shape {
    push: f32,
    light: f32,
    beam: f32,
    back: f32,
    absorb: f32,
}

/// How many times a second the picture's wave turns for a note of `hz`: 1.2
/// for 40 Hz, rising with pitch but far more gently, to 11 at most.
pub fn shown_frequency(hz: f32) -> f32 {
    const LOWEST: f32 = 1.2;
    const POWER: f32 = 0.4346;
    (LOWEST * (hz.max(1.0) / 40.0).powf(POWER)).clamp(0.8, 11.0)
}

/// The middle of spectrum band `bin`, in Hz.
fn bin_hz(bin: usize) -> f32 {
    20.0 * (SPECTRUM_TOP / 20.0).powf((bin as f32 + 0.5) / SPECTRUM_BINS as f32)
}

fn rms(values: &[f32]) -> f32 {
    (values.iter().map(|v| v * v).sum::<f32>() / values.len().max(1) as f32).sqrt()
}

/// Moves each driver's cone with its own band of the audio. A frame holds
/// about 23 ms of each band, which is a whole cycle of sub-bass, so a cone
/// can't be drawn at one position: like a camera's shutter, the picture shows
/// where it went over the frame and how long it stayed at each place.
///
/// Each driver's travel is relative to its own typical level, so a quiet
/// master still moves, but the shape and timing of the motion are the
/// signal's.
#[derive(Debug, Clone)]
pub struct Cones {
    /// Each driver's travel this frame, innermost then outermost, in meters.
    pub travel: [Vec2; DRIVERS],
    /// For each driver, the share of the frame its cone spent at each of
    /// `TAPS` evenly spaced positions across `travel`. Each adds up to 1.
    pub dwell: [[f32; TAPS]; DRIVERS],
    /// How hard the subwoofer is pushing the air in front of it, 0 to 1.
    pub air: f32,
    /// Each driver's level against its own typical level: 1 is typical.
    pub loudness: [f32; DRIVERS],
    /// Travel as a fraction of each driver's limit, -1 to 1.
    reach: [Vec2; DRIVERS],
    references: [f32; DRIVERS],
    mix_reference: f32,
}

impl Default for Cones {
    fn default() -> Self {
        Self {
            travel: [Vec2::ZERO; DRIVERS],
            dwell: [[1.0 / TAPS as f32; TAPS]; DRIVERS],
            air: 0.0,
            loudness: [0.0; DRIVERS],
            reach: [Vec2::ZERO; DRIVERS],
            references: [0.0; DRIVERS],
            mix_reference: 0.0,
        }
    }
}

impl Cones {
    pub fn update(
        &mut self,
        dt: f32,
        waveform: &[f32; WAVEFORM_SAMPLES],
        bands: &[[f32; WAVEFORM_SAMPLES]; DECON_BANDS],
        playing: bool,
    ) {
        if playing {
            let level = rms(waveform);
            let seconds = if level > self.mix_reference {
                REFERENCE_RISE
            } else {
                REFERENCE_FALL
            };
            self.mix_reference = ease(self.mix_reference, level, seconds, dt);
        }
        for d in 0..DRIVERS {
            if playing {
                self.follow_driver(d, dt, bands);
            } else {
                self.settle(d, dt);
            }
            self.travel[d] = self.reach[d] * DRIVER_TRAVEL[d];
        }
        let sub = self.reach[0];
        let push = ((sub.y - sub.x) / 2.0).min(1.0);
        let seconds = if push > self.air { AIR_RISE } else { AIR_FALL };
        self.air = ease(self.air, push, seconds, dt);
    }

    fn follow_driver(&mut self, d: usize, dt: f32, bands: &[[f32; WAVEFORM_SAMPLES]; DECON_BANDS]) {
        let mut signal = [0.0; WAVEFORM_SAMPLES];
        for &band in DRIVER_BANDS[d] {
            for (sum, value) in signal.iter_mut().zip(&bands[band]) {
                *sum += value;
            }
        }
        let level = rms(&signal);
        let seconds = if level > self.references[d] {
            REFERENCE_RISE
        } else {
            REFERENCE_FALL
        };
        self.references[d] = ease(self.references[d], level, seconds, dt);
        let reference = self.references[d]
            .max(self.mix_reference * REFERENCE_SHARE)
            .max(REFERENCE_FLOOR);
        let scale = 1.0 / (reference * PEAK_RMS);
        self.loudness[d] = level / reference;
        let mut low = 0.0_f32;
        let mut high = 0.0_f32;
        for value in &mut signal {
            *value = (*value * scale).clamp(-1.0, 1.0);
            low = low.min(*value);
            high = high.max(*value);
        }

        // The widest travel shows at once and narrows as the eye lets it go.
        let reach = &mut self.reach[d];
        reach.x = if low < reach.x {
            low
        } else {
            ease(reach.x, low, TRAVEL_HOLD, dt)
        };
        reach.y = if high > reach.y {
            high
        } else {
            ease(reach.y, high, TRAVEL_HOLD, dt)
        };

        // Where the cone spent this frame, measured across the travel drawn.
        let mut counts = [0.0; TAPS];
        let span = reach.y - reach.x;
        if span > 1e-6 {
            for &value in &signal {
                // A share of TAPS, so it fits.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let slot = (((value - reach.x) / span * TAPS as f32).floor().max(0.0) as usize)
                    .min(TAPS - 1);
                counts[slot] += 1.0 / WAVEFORM_SAMPLES as f32;
            }
        } else {
            counts = [1.0 / TAPS as f32; TAPS];
        }
        let dwell = &mut self.dwell[d];
        for (share, target) in dwell.iter_mut().zip(counts) {
            *share = ease(*share, target, DWELL_SECONDS, dt);
        }
        let sum: f32 = dwell.iter().sum();
        if sum > 0.0 {
            for share in dwell.iter_mut() {
                *share /= sum;
            }
        }
    }

    fn settle(&mut self, d: usize, dt: f32) {
        let reach = &mut self.reach[d];
        reach.x = ease(reach.x, 0.0, SETTLE_SECONDS, dt);
        reach.y = ease(reach.y, 0.0, SETTLE_SECONDS, dt);
        self.loudness[d] = 0.0;
    }
}

/// The sound each driver sends into the room, remembered long enough to
/// cross it. A driver's wave is `strength × sin(phase)`: its phase turns at
/// the shown frequency of the driver's pitch, and its strength follows the
/// driver's band.
#[derive(Debug, Clone)]
pub struct Waves {
    /// Per driver, strength and phase now.
    strength: [f32; DRIVERS],
    phase: [f32; DRIVERS],
    quiet: [bool; DRIVERS],
    /// Per driver, its pitch in Hz.
    pub pitch: [f32; DRIVERS],
    /// Per driver, `HISTORY` samples from the newest: how far the air is
    /// pushed out (x) and how compressed it is (y), each about -1 to 1.
    history: [[Vec2; HISTORY]; DRIVERS],
    /// Where the newest sample is in `history`.
    head: usize,
    /// Seconds since the newest sample.
    pub since: f32,
}

impl Default for Waves {
    fn default() -> Self {
        Self {
            strength: [0.0; DRIVERS],
            phase: [0.0; DRIVERS],
            quiet: [true; DRIVERS],
            pitch: RESTING_PITCH,
            history: [[Vec2::ZERO; HISTORY]; DRIVERS],
            head: 0,
            since: 0.0,
        }
    }
}

impl Waves {
    pub fn update(&mut self, dt: f32, frame: &Frame, cones: &Cones) {
        let before_strength = self.strength;
        let mut before_phase = self.phase;
        for d in 0..DRIVERS {
            if let Some(hz) = loudest_pitch(&frame.spectrum, DRIVER_RANGE[d]) {
                let pitch = ease(self.pitch[d].ln(), hz.ln(), PITCH_SECONDS, dt);
                self.pitch[d] = pitch.exp();
            }
            let target = if frame.playing {
                (cones.loudness[d] * 0.8).min(LOUDEST)
            } else {
                0.0
            };
            let seconds = if target > self.strength[d] {
                SWELL_SECONDS
            } else {
                FADE_SECONDS[d]
            };
            self.strength[d] = ease(self.strength[d], target, seconds, dt);
            let turn = std::f32::consts::TAU * shown_frequency(self.pitch[d]) * dt;
            if self.strength[d] < QUIET {
                self.quiet[d] = true;
            } else if self.quiet[d] && target > ONSET {
                // A new sound after silence starts by pushing the air out.
                self.quiet[d] = false;
                self.phase[d] = 0.0;
                before_phase[d] = 0.0;
            }
            self.phase[d] += turn;
        }
        // Sample at a steady rate, whatever the frame rate, between the
        // last update and this one.
        let step = 1.0 / HISTORY_RATE;
        let mut time = self.since + dt;
        while time >= step {
            time -= step;
            let share = if dt > 0.0 { 1.0 - time / dt } else { 1.0 };
            self.head = (self.head + 1) % HISTORY;
            for d in 0..DRIVERS {
                let strength = before_strength[d] + (self.strength[d] - before_strength[d]) * share;
                let phase = before_phase[d] + (self.phase[d] - before_phase[d]) * share;
                self.history[d][self.head] = Vec2::new(phase.sin(), phase.cos()) * strength;
            }
        }
        self.since = time;
        // Keep phases small, a whole number of turns at a time.
        for phase in &mut self.phase {
            *phase %= std::f32::consts::TAU;
        }
    }

    /// Driver `d`'s air `seconds` before its newest sample, blended between
    /// samples, and zero before its history starts.
    pub fn at(&self, driver: usize, seconds: f32) -> Vec2 {
        let place = (seconds.max(0.0) * HISTORY_RATE).min(HISTORY as f32 - 1.0);
        // Within the history, so it fits.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let index = (place as usize).min(HISTORY - 2);
        let share = place - index as f32;
        let history = &self.history[driver];
        let newer = history[(self.head + HISTORY - index) % HISTORY];
        let older = history[(self.head + HISTORY - index - 1) % HISTORY];
        newer.lerp(older, share)
    }

    /// The newest sample of each driver: how far its air, and its cone, are
    /// pushed out now.
    pub fn now(&self) -> [Vec2; DRIVERS] {
        std::array::from_fn(|d| self.at(d, 0.0))
    }

    /// Every driver's history from the newest sample, as `history` in
    /// `common.wgsl` reads it.
    pub fn unrolled(&self) -> Vec<f32> {
        let mut all = Vec::with_capacity(DRIVERS * HISTORY * 2);
        for history in &self.history {
            for i in 0..HISTORY {
                let sample = history[(self.head + HISTORY - i) % HISTORY];
                all.extend_from_slice(&[sample.x, sample.y]);
            }
        }
        all
    }
}

/// The pitch of the loudest band of the spectrum within `range`, if any is
/// loud enough to have one.
fn loudest_pitch(spectrum: &[f32; SPECTRUM_BINS], [low, high]: [f32; 2]) -> Option<f32> {
    (0..SPECTRUM_BINS)
        .filter(|&bin| (low..high).contains(&bin_hz(bin)) && spectrum[bin] > PITCH_FLOOR)
        .max_by(|&a, &b| spectrum[a].total_cmp(&spectrum[b]))
        .map(bin_hz)
}

/// The air in the room: how each particle is moved by the sound reaching it.
pub struct Field;

impl Field {
    /// Each source's center, and its push, as `sources` in `common.wgsl`.
    pub fn sources() -> [Vec4; SOURCES] {
        std::array::from_fn(|s| Vec3::from_array(SOURCE_AT[s]).extend(SOURCE_SHAPE[s].push))
    }

    /// Each source's light, beam, back, and absorption, as `shapes` in
    /// `common.wgsl`.
    pub fn shapes() -> [Vec4; SOURCES] {
        std::array::from_fn(|s| {
            let shape = SOURCE_SHAPE[s];
            Vec4::new(shape.light, shape.beam, shape.back, shape.absorb)
        })
    }

    /// How strongly source `s` reaches a point `r` meters away at
    /// `cosine` of the angle from straight ahead.
    #[cfg(test)]
    pub fn reach(s: usize, r: f32, cosine: f32) -> f32 {
        let shape = SOURCE_SHAPE[s];
        let ahead = f32::midpoint(1.0, cosine).max(0.0).powf(shape.beam);
        let direction = shape.back + (1.0 - shape.back) * ahead;
        let spread = NEAR_FIELD / (r + NEAR_FIELD);
        direction * spread * (-r * shape.absorb).exp()
    }

    /// How far the air at `point` is moved (meters), and how compressed it
    /// is, as `air.wgsl` works it out. The sound from every source arrives
    /// after the time it takes to travel there, straight and off the floor,
    /// and pushes the air along its way.
    #[cfg(test)]
    pub fn sample(waves: &Waves, point: Vec3) -> (Vec3, f32) {
        let mut moved = Vec3::ZERO;
        let mut squeezed = 0.0;
        let sources = Self::sources();
        let shapes = Self::shapes();
        for s in 0..SOURCES {
            let center = sources[s].truncate();
            for (from, echo) in [
                (center, 1.0),
                (center * Vec3::new(1.0, -1.0, 1.0), FLOOR_ECHO),
            ] {
                let away = point - from;
                let r = away.length().max(0.02);
                let out = away / r;
                let air = waves.at(SOURCE_DRIVER[s], r / SOUND_SPEED);
                let strength = Self::reach(s, r, out.z) * echo;
                moved += out * (air.x * strength * sources[s].w);
                squeezed += air.y * strength * shapes[s].x;
            }
        }
        (moved, squeezed)
    }
}

/// One of the camera's three looks at the speaker.
#[derive(Debug, Clone, Copy)]
struct Look {
    /// Degrees around the speaker from straight in front; + is the viewer's
    /// right.
    yaw: f32,
    /// Degrees above the target.
    pitch: f32,
    distance: f32,
    target: [f32; 3],
    /// Vertical field of view, in degrees.
    fov: f32,
    /// Blur at twice the focus distance, as a share of the picture's height.
    aperture: f32,
    /// The key light: where it is, its color, and its power.
    key: [f32; 3],
    key_color: [f32; 3],
    /// A light from behind that outlines the cabinet: the look's accent.
    rim: [f32; 3],
    rim_color: [f32; 3],
}

const fn scaled(c: [f32; 3], power: f32) -> [f32; 3] {
    [c[0] * power, c[1] * power, c[2] * power]
}

/// The speaker stands on the floor at the origin, its front facing +z. Each
/// look is one light and one accent: warm tungsten on the whole tower, cool
/// steel on the subwoofer up close, and violet light from above, seen from
/// the floor looking up. Unlike the page's, all three look from well off to
/// the side, so the light sheet through the air in front of the speaker is
/// seen nearly face on.
const LOOK_POSES: [Look; LOOKS] = [
    Look {
        yaw: -56.0,
        pitch: 8.0,
        distance: 3.4,
        target: [0.0, 0.6, 0.75],
        fov: 34.0,
        aperture: 0.0035,
        key: [1.3, 2.1, 1.7],
        key_color: scaled([1.0, 0.68, 0.4], 58.0),
        rim: [-1.2, 1.6, -1.4],
        rim_color: scaled([0.35, 0.72, 1.0], 22.0),
    },
    Look {
        yaw: 48.0,
        pitch: 4.0,
        distance: 2.3,
        target: [0.0, 0.42, 0.6],
        fov: 36.0,
        aperture: 0.007,
        key: [-0.8, 1.35, 1.2],
        key_color: scaled([0.62, 0.84, 1.0], 24.0),
        rim: [1.0, 0.9, -0.6],
        rim_color: scaled([1.0, 0.55, 0.25], 9.0),
    },
    Look {
        yaw: 52.0,
        pitch: -14.0,
        distance: 2.7,
        target: [0.0, 0.75, 0.7],
        fov: 44.0,
        aperture: 0.006,
        key: [-0.9, 2.3, 1.1],
        key_color: scaled([0.7, 0.62, 1.0], 42.0),
        rim: [1.1, 1.5, -1.0],
        rim_color: scaled([0.8, 0.5, 1.0], 6.0),
    },
];

/// Seconds the camera takes to settle on a new look, on top of the blend.
const GLIDE_SECONDS: f32 = 0.4;

#[derive(Debug, Clone, Copy, Default)]
struct Pose {
    yaw: f32,
    pitch: f32,
    distance: f32,
    fov: f32,
    aperture: f32,
    target: Vec3,
}

/// Places the camera and lights from the three looks' weights. Every time a
/// look comes back it is seen from the other side, and the camera always
/// drifts a little, so the picture is never quite still.
#[derive(Debug, Clone)]
pub struct Camera {
    pub position: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    /// 1 / tan(half the vertical field of view), focus distance, aperture.
    pub lens: Vec3,
    pub key: Vec3,
    pub key_color: Vec3,
    pub rim: Vec3,
    pub rim_color: Vec3,
    /// Which side each look is seen from: 1, or -1 for its mirror image.
    pub sides: [f32; LOOKS],
    shown: [bool; LOOKS],
    pose: Pose,
    fresh: bool,
    drift: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: Vec3::Z,
            right: Vec3::X,
            up: Vec3::Y,
            forward: Vec3::NEG_Z,
            lens: Vec3::ONE,
            key: Vec3::ZERO,
            key_color: Vec3::ZERO,
            rim: Vec3::ZERO,
            rim_color: Vec3::ZERO,
            sides: [1.0; LOOKS],
            shown: [false; LOOKS],
            pose: Pose::default(),
            fresh: true,
            drift: 0.0,
        }
    }
}

impl Camera {
    pub fn update(&mut self, dt: f32, looks: Vec3) {
        let raw = looks.max(Vec3::ZERO);
        let total = raw.element_sum();
        let weights = if total > 1e-6 { raw / total } else { Vec3::X };
        // A look that has left comes back from the other side.
        for i in 0..LOOKS {
            if weights[i] == 0.0 && self.shown[i] {
                self.sides[i] = -self.sides[i];
            }
            self.shown[i] = weights[i] > 0.0;
        }

        let mut aim = Pose::default();
        let [mut key, mut key_color, mut rim, mut rim_color] = [Vec3::ZERO; 4];
        for (i, look) in LOOK_POSES.iter().enumerate() {
            let w = weights[i];
            if w == 0.0 {
                continue;
            }
            let side = Vec3::new(self.sides[i], 1.0, 1.0);
            aim.yaw += look.yaw * self.sides[i] * w;
            aim.pitch += look.pitch * w;
            aim.distance += look.distance * w;
            aim.fov += look.fov * w;
            aim.aperture += look.aperture * w;
            aim.target += Vec3::from_array(look.target) * side * w;
            key += Vec3::from_array(look.key) * side * w;
            rim += Vec3::from_array(look.rim) * side * w;
            key_color += Vec3::from_array(look.key_color) * w;
            rim_color += Vec3::from_array(look.rim_color) * w;
        }
        (self.key, self.key_color, self.rim, self.rim_color) = (key, key_color, rim, rim_color);

        if self.fresh {
            self.pose = aim;
            self.fresh = false;
        } else {
            let k = 1.0 - (-dt / GLIDE_SECONDS).exp();
            let pose = &mut self.pose;
            pose.yaw += (aim.yaw - pose.yaw) * k;
            pose.pitch += (aim.pitch - pose.pitch) * k;
            pose.distance += (aim.distance - pose.distance) * k;
            pose.fov += (aim.fov - pose.fov) * k;
            pose.aperture += (aim.aperture - pose.aperture) * k;
            pose.target = pose.target.lerp(aim.target, k);
        }

        // A slow drift around the speaker, a couple of degrees at most.
        self.drift += dt;
        let pose = self.pose;
        let turn = (pose.yaw + 2.2 * (self.drift * 0.083).sin()).to_radians();
        let rise = (pose.pitch + 0.9 * (self.drift * 0.061 + 1.3).sin()).to_radians();
        self.position = Vec3::new(turn.sin() * rise.cos(), rise.sin(), turn.cos() * rise.cos())
            * pose.distance
            + pose.target;
        self.forward = (pose.target - self.position).normalize();
        self.right = -Vec3::Y.cross(self.forward).normalize();
        self.up = self.right.cross(self.forward);
        self.lens = Vec3::new(
            1.0 / (pose.fov.to_radians() / 2.0).tan(),
            pose.distance,
            pose.aperture,
        );
    }
}

/// Seconds a change of look takes, as on the page.
const CHANGE_SECONDS: f32 = 1.2;

/// Everything the shaders need to know about this moment.
#[derive(Debug, Clone, Default)]
pub struct Motion {
    pub time: f32,
    pub cones: Cones,
    pub waves: Waves,
    pub camera: Camera,
    /// Weights of the three looks, adding up to 1.
    pub looks: Vec3,
    look: usize,
    next_look: usize,
    change: f32,
}

impl Motion {
    /// Glides to look `look`, or jumps straight there.
    pub fn set_look(&mut self, look: usize, jump: bool) {
        let look = look % LOOKS;
        if jump {
            self.look = look;
            self.change = 1.0;
        } else {
            self.look = self.next_look;
            self.change = 0.0;
        }
        self.next_look = look;
        self.blend_looks(0.0);
        if jump {
            self.camera = Camera::default();
        }
    }

    fn blend_looks(&mut self, dt: f32) {
        if self.next_look != self.look {
            self.change = (self.change + dt / CHANGE_SECONDS).min(1.0);
            if self.change >= 1.0 {
                self.look = self.next_look;
            }
        }
        let blend = smoothstep(0.0, 1.0, self.change);
        self.looks = Vec3::ZERO;
        if self.next_look == self.look {
            self.looks[self.look] = 1.0;
        } else {
            self.looks[self.look] = 1.0 - blend;
            self.looks[self.next_look] = blend;
        }
    }

    pub fn update(&mut self, dt: f32, frame: &Frame) {
        self.time += dt;
        self.blend_looks(dt);
        self.cones
            .update(dt, &frame.waveform, &frame.band_waves, frame.playing);
        self.waves.update(dt, frame, &self.cones);
        self.camera.update(dt, self.looks);
    }

    /// Which look is showing, and which it is heading for.
    pub const fn looks(&self) -> [usize; 2] {
        [self.look, self.next_look]
    }

    /// Each driver's travel as drawn: where the cone goes during the frame,
    /// moved out by how far its wave is pushing now.
    pub fn drawn_travel(&self) -> [Vec2; DRIVERS] {
        let now = self.waves.now();
        std::array::from_fn(|d| self.cones.travel[d] + Vec2::splat(now[d].x * PUMP[d]))
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
mod tests {
    use super::*;

    /// One frame with a sine of `level` in each listed band.
    fn bands(levels: [f32; DECON_BANDS], cycles: f32, phase: f32) -> Frame {
        let mut frame = Frame {
            playing: true,
            ..Frame::default()
        };
        for (band, level) in levels.into_iter().enumerate() {
            for i in 0..WAVEFORM_SAMPLES {
                let value = level
                    * ((i as f32 / WAVEFORM_SAMPLES as f32 * cycles + phase)
                        * std::f32::consts::TAU)
                        .sin();
                frame.band_waves[band][i] = value;
                frame.waveform[i] += value;
            }
        }
        frame
    }

    fn play_cones(cones: &mut Cones, levels: [f32; DECON_BANDS], seconds: f32, playing: bool) {
        let frames = (seconds * 60.0).round() as usize;
        for f in 0..frames {
            let frame = bands(levels, 1.3, f as f32 * 0.37);
            cones.update(1.0 / 60.0, &frame.waveform, &frame.band_waves, playing);
        }
    }

    fn width(v: Vec2) -> f32 {
        v.y - v.x
    }

    #[test]
    fn keeps_every_cone_at_rest_in_silence() {
        let mut cones = Cones::default();
        play_cones(&mut cones, [0.0; 4], 2.0, true);
        for travel in cones.travel {
            assert_eq!(travel, Vec2::ZERO);
        }
        assert_eq!(cones.air, 0.0);
    }

    #[test]
    fn moves_each_driver_only_with_its_own_bands() {
        let mut cones = Cones::default();
        play_cones(&mut cones, [0.4, 0.0, 0.0, 0.0], 3.0, true);
        let [sub, woofer, tweeter] = cones.travel;
        assert!(width(sub) > DRIVER_TRAVEL[0] * 0.8);
        assert_eq!(width(woofer), 0.0);
        assert_eq!(width(tweeter), 0.0);

        // The woofer plays both the bass and mids bands.
        let mut mids = Cones::default();
        play_cones(&mut mids, [0.0, 0.0, 0.3, 0.0], 3.0, true);
        assert_eq!(width(mids.travel[0]), 0.0);
        assert!(width(mids.travel[1]) > DRIVER_TRAVEL[1] * 0.8);
    }

    #[test]
    fn travels_as_far_on_a_quiet_master_as_on_a_loud_one() {
        let mut loud = Cones::default();
        let mut quiet = Cones::default();
        play_cones(&mut loud, [0.5, 0.2, 0.1, 0.05], 12.0, true);
        play_cones(&mut quiet, [0.05, 0.02, 0.01, 0.005], 12.0, true);
        for d in 0..DRIVERS {
            let (a, b) = (width(loud.travel[d]), width(quiet.travel[d]));
            assert!((a - b).abs() < 1e-4, "driver {d}: {a} against {b}");
        }
    }

    #[test]
    fn spends_a_sines_time_mostly_near_the_ends_of_its_travel() {
        let mut cones = Cones::default();
        play_cones(&mut cones, [0.4, 0.0, 0.0, 0.0], 3.0, true);
        let dwell = cones.dwell[0];
        assert!((dwell.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!(dwell[0] > dwell[1]);
        assert!(dwell[TAPS - 1] > dwell[TAPS - 2]);
    }

    #[test]
    fn swells_at_once_on_a_hit_and_narrows_after_it() {
        let mut cones = Cones::default();
        // The rest of the mix plays while the sub-bass waits for a kick.
        play_cones(&mut cones, [0.0, 0.2, 0.2, 0.05], 4.0, true);
        assert_eq!(width(cones.travel[0]), 0.0);
        play_cones(&mut cones, [0.4, 0.2, 0.2, 0.05], 1.0 / 60.0, true);
        let hit = width(cones.travel[0]);
        assert!(hit > DRIVER_TRAVEL[0]);
        let air = cones.air;
        assert!(air > 0.2);
        play_cones(&mut cones, [0.0, 0.2, 0.2, 0.05], 0.5, true);
        assert!(width(cones.travel[0]) < hit * 0.5);
        assert!(cones.air < air);
    }

    #[test]
    fn settles_every_cone_back_to_rest_when_playback_pauses() {
        let mut cones = Cones::default();
        play_cones(&mut cones, [0.4, 0.2, 0.2, 0.1], 2.0, true);
        play_cones(&mut cones, [0.4, 0.2, 0.2, 0.1], 1.5, false);
        for travel in cones.travel {
            assert!(travel.abs().max_element() < 1e-4);
        }
    }

    /// Plays `seconds` of the given bands through the whole motion, with the
    /// spectrum showing a note of `hz` in each band that plays.
    fn play(motion: &mut Motion, levels: [f32; DECON_BANDS], seconds: f32) {
        let frames = (seconds * 60.0).round() as usize;
        for f in 0..frames {
            let mut frame = bands(levels, 1.3, f as f32 * 0.37);
            frame.playing = levels.iter().any(|&l| l >= 0.0);
            motion.update(1.0 / 60.0, &frame);
        }
    }

    fn with_pitch(frame: &mut Frame, hz: f32) {
        let bin = (0..SPECTRUM_BINS)
            .min_by(|&a, &b| (bin_hz(a) - hz).abs().total_cmp(&(bin_hz(b) - hz).abs()))
            .unwrap();
        frame.spectrum[bin] = 0.8;
    }

    #[test]
    fn sends_no_sound_into_the_room_in_silence() {
        let mut motion = Motion::default();
        play(&mut motion, [0.0; 4], 3.0);
        assert!(motion.waves.unrolled().iter().all(|&v| v == 0.0));
        let (moved, squeezed) = Field::sample(&motion.waves, Vec3::new(0.2, 0.6, 1.0));
        assert_eq!(moved, Vec3::ZERO);
        assert_eq!(squeezed, 0.0);
    }

    #[test]
    fn a_kick_leaves_the_subwoofer_as_a_compression_first() {
        let mut motion = Motion::default();
        play(&mut motion, [0.0, 0.05, 0.05, 0.01], 3.0);
        play(&mut motion, [0.5, 0.05, 0.05, 0.01], 0.12);
        play(&mut motion, [0.0, 0.05, 0.05, 0.01], 0.3);
        // The front of the kick is the oldest part of it still remembered.
        let first = (0..HISTORY)
            .rev()
            .map(|i| motion.waves.at(0, i as f32 / HISTORY_RATE))
            .find(|air| air.length() > 0.05)
            .expect("the kick is in the history");
        assert!(first.y > 0.0, "the front should be squeezed: {first}");
        assert!(first.x >= 0.0, "and pushed outward: {first}");
    }

    #[test]
    fn the_cone_pumps_with_its_own_wave() {
        let mut motion = Motion::default();
        play(&mut motion, [0.5, 0.0, 0.0, 0.0], 0.1);
        let pushed = motion.waves.now()[0].x;
        assert!(pushed > 0.05);
        let drawn = motion.drawn_travel()[0];
        let middle = f32::midpoint(drawn.x, drawn.y);
        let still = f32::midpoint(motion.cones.travel[0].x, motion.cones.travel[0].y);
        assert!((middle - still - pushed * PUMP[0]).abs() < 1e-6);
        assert_eq!(motion.drawn_travel()[1], Vec2::ZERO);
    }

    #[test]
    fn sound_reaches_a_point_after_it_has_had_time_to_travel_there() {
        let mut motion = Motion::default();
        play(&mut motion, [0.0; 4], 1.0);
        let ahead = Vec3::new(0.0, 0.355, 0.18 + 1.1);
        // A kick 0.5 s ago hasn't reached a point 1.1 m (one second) away.
        play(&mut motion, [0.5, 0.0, 0.0, 0.0], 0.1);
        play(&mut motion, [0.0, 0.0, 0.0, 0.0], 0.4);
        let (early, _) = Field::sample(&motion.waves, ahead);
        assert!(early.length() < 1e-4, "arrived early: {early}");
        // By a second after it started, it has.
        play(&mut motion, [0.0, 0.0, 0.0, 0.0], 0.55);
        let (arrived, _) = Field::sample(&motion.waves, ahead);
        assert!(arrived.length() > 1e-3, "never arrived: {arrived}");
    }

    #[test]
    fn moves_the_air_along_the_way_the_sound_travels() {
        let mut motion = Motion::default();
        // The tweeter alone, at a point far above the floor's echo.
        play(&mut motion, [0.0, 0.0, 0.0, 0.5], 0.6);
        let source = Vec3::from_array(SOURCE_AT[2]);
        let point = source + Vec3::new(0.15, 0.1, 0.4);
        let mut squeezed_seen = false;
        let mut largest = 0.0_f32;
        for _ in 0..30 {
            play(&mut motion, [0.0, 0.0, 0.0, 0.5], 1.0 / 60.0);
            let r = point - source;
            let air = motion.waves.at(2, r.length() / SOUND_SPEED);
            let (moved, squeezed) = Field::sample(&motion.waves, point);
            largest = largest.max(moved.length());
            if air.y.abs() > 0.1 {
                squeezed_seen |= squeezed.abs() > 0.0;
            }
            let along = moved.normalize_or_zero().dot(r.normalize()).abs();
            if moved.length() > 1e-3 {
                assert!(along > 0.95, "moved across the sound's path: {along}");
            }
        }
        assert!(largest > 1e-3 && squeezed_seen);
    }

    #[test]
    fn falls_off_with_distance() {
        for s in 0..SOURCES {
            let near = Field::reach(s, 0.3, 1.0);
            let far = Field::reach(s, 2.0, 1.0);
            assert!(far < near * 0.35, "source {s}: {far} against {near}");
            // Spreading like a sphere far from the source.
            let farther = Field::reach(s, 4.0, 1.0);
            assert!(farther < far * 0.6);
        }
    }

    #[test]
    fn the_tweeter_beams_ahead_and_the_bass_spreads_everywhere() {
        let off = 60.0_f32.to_radians().cos();
        let share = |s| Field::reach(s, 1.0, off) / Field::reach(s, 1.0, 1.0);
        let behind = |s| Field::reach(s, 1.0, -1.0) / Field::reach(s, 1.0, 1.0);
        assert!(share(2) < 0.2, "tweeter at 60°: {}", share(2));
        assert!(share(1) > share(2));
        assert!(share(0) > 0.8, "subwoofer at 60°: {}", share(0));
        assert!(behind(0) > 0.5 && behind(2) < 0.05);
    }

    #[test]
    fn the_floors_echo_arrives_after_the_sound_itself() {
        let source = Vec3::from_array(SOURCE_AT[0]);
        let point = Vec3::new(0.0, 0.5, 1.2);
        let direct = (point - source).length();
        let echo = (point - source * Vec3::new(1.0, -1.0, 1.0)).length();
        assert!(echo > direct + 0.05);
        // And it is fainter.
        let away = point - source;
        assert!(Field::reach(0, echo, away.z / echo) * FLOOR_ECHO < Field::reach(0, direct, 1.0));
    }

    #[test]
    fn higher_notes_make_shorter_waves() {
        let wavelength = |hz| SOUND_SPEED / shown_frequency(hz);
        assert!(wavelength(40.0) > 0.8 && wavelength(40.0) < 1.0);
        assert!(wavelength(100.0) > wavelength(400.0));
        assert!(wavelength(400.0) > wavelength(5_000.0));
        assert!(wavelength(10_000.0) > 0.08);

        let mut low = Motion::default();
        let mut high = Motion::default();
        for (motion, hz) in [(&mut low, 45.0), (&mut high, 110.0)] {
            for _ in 0..60 {
                let mut frame = bands([0.4, 0.0, 0.0, 0.0], 1.3, 0.0);
                with_pitch(&mut frame, hz);
                motion.update(1.0 / 60.0, &frame);
            }
        }
        assert!(high.waves.pitch[0] > 1.8 * low.waves.pitch[0]);
    }

    #[test]
    fn samples_history_at_a_steady_rate_on_any_display() {
        let run = |fps: f32| {
            let mut motion = Motion::default();
            let frames = (fps * 1.5).round() as usize;
            for f in 0..frames {
                let mut frame = bands([0.4, 0.0, 0.0, 0.0], 1.3, f as f32 * 0.37);
                with_pitch(&mut frame, 60.0);
                motion.update(1.0 / fps, &frame);
            }
            motion.waves.at(0, 0.5)
        };
        let (sixty, one_twenty) = (run(60.0), run(120.0));
        assert!(
            (sixty - one_twenty).length() < 0.05,
            "{sixty} against {one_twenty}"
        );
    }

    #[test]
    fn the_air_settles_when_playback_pauses() {
        let mut motion = Motion::default();
        play(&mut motion, [0.4, 0.2, 0.2, 0.1], 2.0);
        for _ in 0..360 {
            motion.update(1.0 / 60.0, &Frame::default());
        }
        assert!(motion.waves.unrolled().iter().all(|v| v.abs() < 1e-3));
    }

    fn look(i: usize) -> Vec3 {
        let mut weights = Vec3::ZERO;
        weights[i] = 1.0;
        weights
    }

    #[test]
    fn starts_on_the_first_look_looking_at_the_speaker_from_in_front() {
        let mut camera = Camera::default();
        camera.update(1.0 / 60.0, look(0));
        let first = LOOK_POSES[0];
        let target = Vec3::from_array(first.target);
        assert!((camera.position.distance(target) - first.distance).abs() < 1e-3);
        assert!(camera.position.z > 1.0);
        assert!((camera.forward.length() - 1.0).abs() < 1e-6);
        assert!(camera.right.dot(camera.forward).abs() < 1e-6);
        assert!(camera.up.y > 0.9);
    }

    #[test]
    fn glides_between_looks_without_jumping() {
        let mut camera = Camera::default();
        camera.update(1.0 / 60.0, Vec3::X);
        let mut previous = camera.position;
        let mut largest = 0.0_f32;
        for f in 1..=240 {
            let blend = (f as f32 / 72.0).min(1.0);
            camera.update(1.0 / 60.0, Vec3::new(1.0 - blend, blend, 0.0));
            largest = largest.max(camera.position.distance(previous));
            previous = camera.position;
        }
        // Under 8 cm a frame on a sweep of about 100 degrees, 4 m around.
        assert!(largest < 0.08, "{largest}");
        let second = LOOK_POSES[1];
        let target = Vec3::from_array(second.target);
        assert!((camera.position.distance(target) - second.distance).abs() < 0.05);
    }

    #[test]
    fn sees_a_look_from_the_other_side_each_time_it_comes_back() {
        let mut camera = Camera::default();
        camera.update(1.0 / 60.0, look(0));
        let first_side = camera.position.x.signum();
        camera.update(1.0 / 60.0, look(1));
        camera.update(1.0 / 60.0, look(2));
        assert_eq!(camera.sides[0], -1.0);
        for _ in 0..300 {
            camera.update(1.0 / 60.0, look(0));
        }
        assert_eq!(camera.position.x.signum(), -first_side);

        let mut camera = Camera::default();
        camera.update(1.0 / 60.0, look(0));
        assert_eq!(camera.position.x.signum(), first_side);
    }

    #[test]
    fn changes_look_smoothly_and_settles_on_the_new_one() {
        let mut motion = Motion::default();
        motion.set_look(1, false);
        play(&mut motion, [0.0; 4], 0.6);
        let halfway = motion.looks;
        assert!(halfway.x > 0.2 && halfway.y > 0.2);
        assert!((halfway.element_sum() - 1.0).abs() < 1e-5);
        play(&mut motion, [0.0; 4], 1.0);
        assert_eq!(motion.looks(), [1, 1]);
        motion.set_look(2, true);
        assert_eq!(motion.looks, Vec3::Z);
    }
}
