//! Loudness and bass, scaled so quiet and loud masters both use the full
//! range. A port of the page's former `loudness.ts`.

use crate::frame::Frame;

/// Loudness at or below this maps to 0; 0 LUFS maps to 1.
const UNIT_FLOOR_LUFS: f32 = -60.0;

/// Moves `from` toward `to`, covering 63% of the way every `seconds`.
pub(crate) fn ease(from: f32, to: f32, seconds: f32, dt: f32) -> f32 {
    from + (to - from) * (1.0 - (-dt / seconds).exp())
}

pub(crate) fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How strongly a hit `age` seconds old still shows: it swells in over `rise`
/// seconds and fades with time constant `fall`, so nothing appears or vanishes
/// in a single frame. A port of `envelope` in `hitHistory.ts`.
pub(crate) fn envelope(age: f32, rise: f32, fall: f32) -> f32 {
    smoothstep(0.0, rise, age) * (-age / fall).exp()
}

/// Maps loudness in LUFS onto 0 to 1, linear in decibels.
pub fn lufs_to_unit(lufs: f32) -> f32 {
    ((lufs - UNIT_FLOOR_LUFS) / -UNIT_FLOOR_LUFS).clamp(0.0, 1.0)
}

/// Follows a slow floor and ceiling of its input. Silence freezes both, so a
/// pause keeps the learned range, and a new track adapts quickly at first.
#[derive(Debug, Clone)]
struct AdaptiveLevel {
    value: f32,
    smoothed: f32,
    floor: f32,
    ceiling: f32,
    heard: f32,
    tuning: Tuning,
}

#[derive(Debug, Clone, Copy)]
struct Tuning {
    gate: f32,
    min_span: f32,
    floor: f32,
    ceiling: f32,
    /// Rates per second.
    input: f32,
    ceiling_attack: f32,
    ceiling_release: f32,
    floor_fall: f32,
    floor_rise: f32,
    output: f32,
    warmup: f32,
    warmup_boost: f32,
}

const LOUDNESS: Tuning = Tuning {
    gate: 10.0 / 60.0,
    min_span: 0.1,
    floor: 0.6,
    ceiling: 50.0 / 60.0,
    input: 8.0,
    ceiling_attack: 3.5,
    ceiling_release: 0.06,
    floor_fall: 1.2,
    floor_rise: 0.08,
    output: 2.2,
    warmup: 3.0,
    warmup_boost: 8.0,
};

const BASS: Tuning = Tuning {
    gate: 0.05,
    min_span: 0.08,
    floor: 0.15,
    ceiling: 0.55,
    input: f32::INFINITY,
    ceiling_attack: 20.0,
    ceiling_release: 0.2,
    floor_fall: 6.0,
    floor_rise: 0.35,
    output: f32::INFINITY,
    warmup: 2.0,
    warmup_boost: 6.0,
};

impl AdaptiveLevel {
    fn new(tuning: Tuning) -> Self {
        Self {
            value: 0.0,
            smoothed: 0.0,
            floor: tuning.floor,
            ceiling: tuning.ceiling,
            heard: 0.0,
            tuning,
        }
    }

    /// Forgets everything learned and starts from the tuning's range.
    fn reset(&mut self) {
        *self = Self::new(self.tuning);
    }

    /// Starts from a known range instead of learning one, and skips the
    /// warmup, since the range is already right.
    fn seed(&mut self, floor: f32, ceiling: f32) {
        if !floor.is_finite() || !ceiling.is_finite() {
            return;
        }
        let t = self.tuning;
        self.floor = floor.clamp(0.0, 1.0 - t.min_span);
        self.ceiling = ceiling
            .clamp(self.floor + t.min_span, 1.0)
            .max(self.floor + t.min_span);
        self.heard = t.warmup;
    }

    fn update(&mut self, dt: f32, input: f32, playing: bool) {
        let t = self.tuning;
        let toward = |from: f32, to: f32, rate: f32| {
            // An infinite rate follows at once, even over a step of 0 s, where
            // the product would be NaN.
            let share = if rate.is_infinite() {
                1.0
            } else {
                1.0 - (-rate * dt).exp()
            };
            from + (to - from) * share
        };
        let level = if playing { input.clamp(0.0, 1.0) } else { 0.0 };
        self.smoothed = toward(self.smoothed, level, t.input);
        let x = self.smoothed;
        let audible = playing && x > t.gate;
        if audible {
            self.heard += dt;
            let boost = if self.heard < t.warmup {
                t.warmup_boost
            } else {
                1.0
            };
            let half = t.min_span * 0.5;
            self.ceiling = if x > self.ceiling {
                toward(self.ceiling, x, t.ceiling_attack * boost)
            } else {
                toward(self.ceiling, x + half, t.ceiling_release * boost)
            };
            self.floor = if x < self.floor {
                toward(self.floor, x, t.floor_fall * boost)
            } else {
                toward(self.floor, x - half, t.floor_rise * boost)
            };
            self.floor = self.floor.min(1.0 - t.min_span);
            self.ceiling = self.ceiling.max(self.floor + t.min_span);
        }
        let target = if audible {
            ((x - self.floor) / (self.ceiling - self.floor)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.value = toward(self.value, target, t.output);
    }
}

/// A track's audited loudness, used to start the loudness level in the right
/// range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessReference {
    pub integrated_lufs: f32,
    /// EBU Tech 3342 loudness range, in LU.
    pub range_lu: f32,
}

/// Normalized levels, each 0 to 1. One set serves every visualizer, so
/// switching never starts cold. A port of `AudioLevelTracker`.
#[derive(Debug, Clone)]
pub struct Levels {
    pub loudness: f32,
    pub bass: f32,
    pub mids: f32,
    pub highs: f32,
    loudness_level: AdaptiveLevel,
    bass_level: AdaptiveLevel,
    /// The duration of the track being followed, once a frame has said.
    duration: Option<f32>,
    reference: Option<LoudnessReference>,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            loudness: 0.0,
            bass: 0.0,
            mids: 0.0,
            highs: 0.0,
            loudness_level: AdaptiveLevel::new(LOUDNESS),
            bass_level: AdaptiveLevel::new(BASS),
            duration: None,
            reference: None,
        }
    }
}

impl Levels {
    pub fn reference(&self) -> Option<LoudnessReference> {
        self.reference
    }

    /// Starts the loudness level in the track's audited range, or goes back
    /// to learning it during the warmup when there is no audit.
    pub fn set_reference(&mut self, reference: Option<LoudnessReference>) {
        self.reference = reference;
        if reference.is_some() {
            self.apply_reference();
        } else {
            self.loudness_level.reset();
        }
    }

    fn apply_reference(&mut self) {
        let Some(reference) = self.reference else {
            return;
        };
        let range = if reference.range_lu.is_finite() {
            reference.range_lu
        } else {
            6.0
        }
        .clamp(3.0, 20.0);
        // Momentary loudness spends most of its time within roughly the
        // loudness range below the integrated level and a few LU above it.
        self.loudness_level.seed(
            lufs_to_unit(reference.integrated_lufs - range * 0.5 - 4.0),
            lufs_to_unit(reference.integrated_lufs + 3.0),
        );
    }

    pub fn update(&mut self, dt: f32, frame: &Frame) {
        // Another duration means another track, with its own mastering. The
        // first one heard is the track the reference was made for.
        if frame.playing {
            match self.duration {
                None => self.duration = Some(frame.duration),
                Some(known) if (frame.duration - known).abs() > 0.05 => {
                    *self = Self {
                        duration: Some(frame.duration),
                        reference: self.reference,
                        ..Self::default()
                    };
                    self.apply_reference();
                }
                Some(_) => {}
            }
        }
        let unit = |v: f32| {
            if frame.playing {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        self.mids = unit(frame.mids);
        self.highs = unit(frame.highs);
        self.loudness_level
            .update(dt, lufs_to_unit(frame.momentary_lufs), frame.playing);
        self.loudness = self.loudness_level.value;
        self.bass_level.update(
            dt,
            unit(frame.sub_bass) * 0.7 + unit(frame.bass) * 0.3,
            frame.playing,
        );
        self.bass = self.bass_level.value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(lufs: f32, bass: f32) -> Levels {
        let mut levels = Levels::default();
        let mut frame = Frame {
            playing: true,
            duration: 100.0,
            ..Frame::default()
        };
        for i in 0..1_200 {
            // Four seconds quieter, four louder, like a verse and a chorus.
            let lift = if (i / 240) % 2 == 0 { 0.0 } else { 6.0 };
            frame.momentary_lufs = lufs + lift;
            frame.sub_bass = bass;
            levels.update(1.0 / 60.0, &frame);
        }
        levels
    }

    #[test]
    fn quiet_and_loud_masters_reach_similar_levels() {
        let quiet = settle(-26.0, 0.2).loudness;
        let loud = settle(-12.0, 0.2).loudness;
        assert!((quiet - loud).abs() < 0.15, "{quiet} vs {loud}");
    }

    /// Four seconds at a time: two at `base`, then two 12 LU quieter.
    fn phrase(time: f32, base: f32) -> f32 {
        lufs_to_unit(if time % 4.0 < 2.0 { base } else { base - 12.0 })
    }

    /// Plays `input` and returns the lowest and highest level of the last
    /// four seconds.
    fn play(
        level: &mut AdaptiveLevel,
        seconds: u16,
        fps: u16,
        input: impl Fn(f32) -> f32,
    ) -> (f32, f32) {
        let frames = u32::from(seconds) * u32::from(fps);
        let mut range = (1.0_f32, 0.0_f32);
        for i in 0..frames {
            let dt = 1.0 / f32::from(fps);
            level.update(dt, input(i as f32 * dt), true);
            if i + 4 * u32::from(fps) >= frames {
                range = (range.0.min(level.value), range.1.max(level.value));
            }
        }
        range
    }

    #[test]
    fn loudness_maps_onto_zero_to_one() {
        for (lufs, unit) in [
            (0.0, 1.0),
            (6.0, 1.0),
            (-20.0, 2.0 / 3.0),
            (-60.0, 0.0),
            (f32::NEG_INFINITY, 0.0),
        ] {
            assert!((lufs_to_unit(lufs) - unit).abs() < 1e-5, "{lufs}");
        }
    }

    #[test]
    fn the_level_does_not_depend_on_the_frame_rate() {
        let at = |fps| {
            let mut level = AdaptiveLevel::new(LOUDNESS);
            play(&mut level, 10, fps, |t| phrase(t, -12.0));
            level.value
        };
        assert!((at(60) - at(120)).abs() < 0.03);
    }

    #[test]
    fn silence_keeps_the_learned_range() {
        let mut level = AdaptiveLevel::new(LOUDNESS);
        let before = play(&mut level, 24, 60, |t| phrase(t, -12.0)).1;
        for _ in 0..600 {
            level.update(1.0 / 60.0, 0.0, false);
        }
        assert!(level.value < 0.01);
        let after = play(&mut level, 4, 60, |t| phrase(t, -12.0)).1;
        assert!((after - before).abs() < 0.05, "{after} vs {before}");
    }

    #[test]
    fn a_steady_signal_settles_mid_range() {
        let mut level = AdaptiveLevel::new(LOUDNESS);
        play(&mut level, 120, 60, |_| lufs_to_unit(-14.0));
        assert!((0.3..0.7).contains(&level.value), "{}", level.value);
    }

    #[test]
    fn bass_kicks_stand_out_from_the_troughs_between_them() {
        let mut level = AdaptiveLevel::new(BASS);
        let (low, high) = play(&mut level, 8, 120, |t| {
            0.3 + 0.4 * (-14.0 * (t % (60.0 / 128.0))).exp()
        });
        assert!(high > 0.85 && low < 0.15, "{low} to {high}");
    }

    #[test]
    fn another_track_starts_fresh() {
        let mut levels = settle(-6.0, 0.5);
        let frame = Frame {
            playing: true,
            duration: 80.0,
            momentary_lufs: -26.0,
            ..Frame::default()
        };
        levels.update(1.0 / 60.0, &frame);
        assert!(levels.loudness < 0.1);
        // It learns the quiet track's range instead of hearing silence.
        for _ in 0..180 {
            levels.update(1.0 / 60.0, &frame);
        }
        assert!(levels.loudness > 0.25, "{}", levels.loudness);
    }

    #[test]
    fn an_absurd_reference_stays_finite() {
        for (integrated_lufs, range_lu) in [(f32::NAN, -5.0), (40.0, 1e9), (-9.0, f32::NAN)] {
            let mut levels = Levels::default();
            levels.set_reference(Some(LoudnessReference {
                integrated_lufs,
                range_lu,
            }));
            let frame = Frame {
                playing: true,
                duration: 100.0,
                momentary_lufs: -10.0,
                ..Frame::default()
            };
            for _ in 0..120 {
                levels.update(1.0 / 60.0, &frame);
                assert!((0.0..=1.0).contains(&levels.loudness));
            }
        }
    }

    #[test]
    fn silence_falls_to_zero() {
        let mut levels = settle(-12.0, 0.5);
        for _ in 0..300 {
            levels.update(1.0 / 60.0, &Frame::default());
        }
        assert!(levels.loudness < 0.01 && levels.bass < 0.01);
    }

    /// The app steps by exactly 0 s when it asks for the visualizer already on
    /// screen.
    #[test]
    fn a_step_of_no_time_keeps_following_the_music() {
        let music = |sub_bass| Frame {
            playing: true,
            duration: 100.0,
            momentary_lufs: -12.0,
            sub_bass,
            ..Frame::default()
        };
        for stopped in [music(0.5), Frame::default()] {
            let mut levels = settle(-12.0, 0.5);
            levels.update(0.0, &stopped);
            assert!((0.0..=1.0).contains(&levels.bass), "{}", levels.bass);
            assert!((0.0..=1.0).contains(&levels.loudness));
            levels.update(1.0 / 60.0, &music(1.0));
            let kick = levels.bass;
            levels.update(1.0 / 60.0, &music(0.1));
            let trough = levels.bass;
            assert!(kick > 0.85 && trough < 0.15, "{kick} then {trough}");
        }
    }
}
