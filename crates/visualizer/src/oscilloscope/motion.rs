//! Moves the Oscilloscope: turns the audio frame into the traces its beam
//! draws. A port of the page's former `oscilloscope.ts` (`OscilloscopeTrace`),
//! with the same tests.
//!
//! An instrument never shows what the signal doesn't contain, so nothing here
//! reacts to the beat: the trace is the waveform, the four band waves, and
//! the five sine partials (one per frequency zone, lowest first), each smoothed a little so the beam
//! doesn't jitter.

// Sample indices are small and the shaders read f32, so these casts cannot
// lose anything that matters.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::LOOKS;
use crate::frame::{DECON_BANDS, Frame, PARTIALS, WAVEFORM_SAMPLES};
use crate::levels::smoothstep;

/// Rows of traces: the live waveform, its smoothed trail, and the bands.
pub const ROWS: usize = 2 + DECON_BANDS;

/// Seconds for the phosphor's afterglow to fall to 1/e. Short, like the P31
/// phosphor of a real scope: a trace that repeats builds up, one that changes
/// every sweep stays faint.
pub const PHOSPHOR_SECONDS: f32 = 0.12;

/// Seconds one look takes to turn into the next.
const CHANGE_SECONDS: f32 = 1.2;

const INITIAL_PEEL_START_SECONDS: f32 = 0.25;
const INITIAL_PEEL_END_SECONDS: f32 = 1.65;

/// How much of the glass's previous glow survives `dt` seconds. Mixing each
/// new frame in by `1 - keep` makes the afterglow independent of the frame
/// rate.
pub fn phosphor_keep(dt: f32) -> f32 {
    (-dt.max(0.0) / PHOSPHOR_SECONDS).exp()
}

/// Finds the first rising zero-crossing near the start of `waveform`, so
/// pitched tones lock steadily onto the graticule.
pub fn find_trigger_start(waveform: &[f32; WAVEFORM_SAMPLES]) -> usize {
    let limit = 32.min(waveform.len() - 1);
    (1..=limit)
        .find(|&i| waveform[i - 1] <= 0.0 && waveform[i] > 0.0)
        .unwrap_or(0)
}

/// The traces, in volts from -1 to 1 along the beam's sweep.
#[derive(Debug, Clone)]
pub struct Trace {
    /// Row 0 is the triggered composite, row 1 its smoothed trail, and rows
    /// 2 to 5 the bands from sub-bass to highs, all clamped to -1 to 1.
    pub rows: [[f32; WAVEFORM_SAMPLES]; ROWS],
    /// Cycles, amplitude, and phase of each Fourier partial, aligned to the
    /// same trigger as the waveform.
    pub partials: [[f32; 3]; PARTIALS],
    /// How far the bands peel apart, from 0 to 1, once the music plays.
    pub spread: f32,
    /// The largest swing from 0 V in each row this frame, so the picture
    /// only looks for a trace where it can be.
    pub reach: [f32; ROWS],
    live: [f32; WAVEFORM_SAMPLES],
    trail: [f32; WAVEFORM_SAMPLES],
    bands: [[f32; WAVEFORM_SAMPLES]; DECON_BANDS],
    elapsed: f32,
}

impl Default for Trace {
    fn default() -> Self {
        Self {
            rows: [[0.0; WAVEFORM_SAMPLES]; ROWS],
            partials: [[0.0; 3]; PARTIALS],
            spread: 0.0,
            reach: [0.0; ROWS],
            live: [0.0; WAVEFORM_SAMPLES],
            trail: [0.0; WAVEFORM_SAMPLES],
            bands: [[0.0; WAVEFORM_SAMPLES]; DECON_BANDS],
            elapsed: 0.0,
        }
    }
}

impl Trace {
    /// Follows `frame` for `dt` seconds. `classic` is true once the look has
    /// folded back into one trace, which holds the bands fully peeled for
    /// the next look.
    pub fn update(&mut self, dt: f32, frame: &Frame, classic: bool) {
        let playing = frame.playing;
        let start = if playing {
            find_trigger_start(&frame.waveform)
        } else {
            0
        };
        let window = WAVEFORM_SAMPLES - start;
        let trail_blend = 1.0 - (-dt * 12.0).exp();
        let live_decay = (-dt * 18.0).exp();
        let band_blend = 1.0 - (-dt * 26.0).exp();

        self.reach = [0.0; ROWS];
        for i in 0..WAVEFORM_SAMPLES {
            let (mut lo, mut hi, mut frac) = (0, 0, 0.0);
            let mut target = 0.0;
            if playing && window > 1 {
                let source =
                    start as f32 + (i as f32 / (WAVEFORM_SAMPLES - 1) as f32) * (window - 1) as f32;
                lo = source.floor() as usize;
                hi = (frame.waveform.len() - 1).min(lo + 1);
                frac = source - lo as f32;
                target = frame.waveform[lo] * (1.0 - frac) + frame.waveform[hi] * frac;
            }
            let live = if playing {
                target
            } else {
                self.live[i] * live_decay
            };
            self.live[i] = live;
            self.trail[i] += (live - self.trail[i]) * trail_blend;
            self.reach[0] = self.reach[0].max(live.abs());
            self.reach[1] = self.reach[1].max(self.trail[i].abs());
            self.rows[0][i] = live.clamp(-1.0, 1.0);
            self.rows[1][i] = self.trail[i].clamp(-1.0, 1.0);

            for band in 0..DECON_BANDS {
                let wave = &frame.band_waves[band];
                let value = if playing {
                    let goal = if window > 1 {
                        wave[lo] * (1.0 - frac) + wave[hi] * frac
                    } else {
                        0.0
                    };
                    self.bands[band][i] + (goal - self.bands[band][i]) * band_blend
                } else {
                    self.bands[band][i] * live_decay
                };
                self.bands[band][i] = value;
                self.reach[2 + band] = self.reach[2 + band].max(value.abs());
                self.rows[2 + band][i] = value.clamp(-1.0, 1.0);
            }
        }

        // Align the Fourier partials to the exact same rising-edge window.
        let span = if window > 1 {
            (window - 1) as f32 / WAVEFORM_SAMPLES as f32
        } else {
            1.0
        };
        let offset = start as f32 / WAVEFORM_SAMPLES as f32;
        let smooth = 1.0 - (-dt * 14.0).exp();
        for (own, [cycles, amp, phase]) in self.partials.iter_mut().zip(frame.partials) {
            if playing {
                let in_window = cycles * span;
                own[0] = if own[1] < 0.005 {
                    in_window
                } else {
                    own[0] + (in_window - own[0]) * smooth
                };
                own[1] += (amp - own[1]) * smooth;
                own[2] = phase + std::f32::consts::TAU * cycles * offset;
            } else {
                own[1] *= live_decay;
            }
        }

        // One initial peel-out when the music first plays, then the bands
        // stay fully apart so that every change is driven by the looks'
        // own cadence.
        if classic {
            self.elapsed = INITIAL_PEEL_END_SECONDS;
            self.spread = 1.0;
        } else {
            if playing && self.elapsed < INITIAL_PEEL_END_SECONDS {
                self.elapsed = (self.elapsed + dt).min(INITIAL_PEEL_END_SECONDS);
            }
            self.spread = smoothstep(
                INITIAL_PEEL_START_SECONDS,
                INITIAL_PEEL_END_SECONDS,
                self.elapsed,
            );
        }
    }
}

/// The traces and the look the scope is in.
#[derive(Debug, Clone)]
pub struct Motion {
    pub trace: Trace,
    /// Weights of the three looks, adding up to 1: the waveform peeled into
    /// its bands, the bands as pure sines, and one classic trace.
    pub variants: [f32; 3],
    /// How much of the last glow survives this frame.
    pub keep: f32,
    /// Seconds in this frame.
    pub dt: f32,
    /// Seconds since the start, for the film grain.
    pub time: f64,
    look: usize,
    next_look: usize,
    change: f32,
    /// The weights the change started from.
    from: [f32; 3],
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            trace: Trace::default(),
            variants: [1.0, 0.0, 0.0],
            keep: 0.0,
            dt: 0.0,
            time: 0.0,
            look: 0,
            next_look: 0,
            change: 0.0,
            from: [1.0, 0.0, 0.0],
        }
    }
}

impl Motion {
    /// Turns into look `look`, from wherever the last change had come, or
    /// jumps there at once.
    pub fn set_look(&mut self, look: usize, jump: bool) {
        let look = look % LOOKS;
        if jump {
            self.look = look;
            self.change = 1.0;
        } else if look != self.next_look {
            self.look = self.next_look;
            self.change = 0.0;
            self.from = self.variants;
        }
        self.next_look = look;
        self.blend_looks(0.0);
    }

    /// The glass starts over with a flat trace, and the bands peel apart
    /// again once the music plays. The look stays.
    pub fn show(&mut self) {
        self.trace = Trace::default();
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
            self.variants = [0.0; 3];
            self.variants[self.look] = 1.0;
        } else {
            self.variants = self.from.map(|weight| weight * (1.0 - blend));
            self.variants[self.next_look] += blend;
        }
    }

    pub fn update(&mut self, dt: f32, frame: &Frame) {
        self.dt = dt;
        self.time += f64::from(dt);
        self.keep = phosphor_keep(dt);
        self.blend_looks(dt);
        self.trace.update(dt, frame, self.variants[2] > 0.99);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing() -> Frame {
        Frame {
            playing: true,
            ..Frame::default()
        }
    }

    #[test]
    fn finds_the_first_rising_zero_crossing_within_the_search_window() {
        let mut wave = [0.0; WAVEFORM_SAMPLES];
        for (i, sample) in wave.iter_mut().enumerate() {
            *sample = (((i as f32 - 10.0) / 24.0) * std::f32::consts::TAU).sin();
        }
        assert_eq!(find_trigger_start(&wave), 11);
    }

    #[test]
    fn falls_back_to_the_start_without_a_crossing() {
        assert_eq!(find_trigger_start(&[0.5; WAVEFORM_SAMPLES]), 0);
    }

    #[test]
    fn centers_on_zero_volts_and_decays_back_when_paused() {
        let mut trace = Trace::default();
        assert!(trace.rows[0][0].abs() < 1e-6);

        let mut frame = playing();
        frame.waveform = [0.8; WAVEFORM_SAMPLES];
        trace.update(1.0 / 60.0, &frame, false);
        assert!(trace.rows[0][0] > 0.7);
        // The trail lags behind the live beam.
        assert!(trace.rows[1][0] > 0.0);
        assert!(trace.rows[1][0] < trace.rows[0][0]);

        frame.playing = false;
        for _ in 0..30 {
            trace.update(1.0 / 30.0, &frame, false);
        }
        assert!(trace.rows[0][0].abs() < 0.01);
        assert!(trace.rows[1][0].abs() < 0.01);
    }

    #[test]
    fn packs_phase_aligned_bands_and_partials_and_peels_open_once() {
        let mut trace = Trace::default();
        assert!(trace.spread.abs() < f32::EPSILON);

        let mut frame = playing();
        for i in 0..WAVEFORM_SAMPLES {
            frame.waveform[i] = (((i as f32 - 8.0) / 24.0) * std::f32::consts::TAU).sin();
            frame.band_waves[0][i] = 0.6;
            frame.band_waves[3][i] = -0.4;
        }
        frame.partials[0] = [4.0, 0.5, 0.25];

        for _ in 0..90 {
            trace.update(1.0 / 30.0, &frame, false);
        }

        // Each row knows how far its trace swings from 0 V.
        assert!((trace.reach[0] - 1.0).abs() < 0.1);
        assert!((trace.reach[2] - 0.6).abs() < 0.01);
        assert!((trace.reach[5] - 0.4).abs() < 0.01);
        assert!(trace.reach[3].abs() < f32::EPSILON);
        // Band 0 (row 2) is positive, band 3 (row 5) is negative.
        assert!(trace.rows[2][0] > 0.5);
        assert!(trace.rows[5][0] < -0.3);
        // Partial 0 is populated and smoothed toward its amplitude.
        assert!(trace.partials[0][0] > 2.5);
        assert!(trace.partials[0][1] > 0.45);
        // The bands have peeled open after a few seconds of playback and stay
        // open, instead of collapsing on a timer of their own.
        assert!((trace.spread - 1.0).abs() < f32::EPSILON);
        for _ in 0..600 {
            trace.update(1.0 / 30.0, &frame, false);
        }
        assert!((trace.spread - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_trigger_window_stretches_the_partials_with_the_waveform() {
        let mut trace = Trace::default();
        let mut frame = playing();
        // Rises through zero at sample 11, inside the search.
        for (i, sample) in frame.waveform.iter_mut().enumerate() {
            *sample = (((i as f32 - 10.0) / 24.0) * std::f32::consts::TAU).sin();
        }
        frame.partials[0] = [5.0, 0.5, 0.0];
        for _ in 0..120 {
            trace.update(1.0 / 60.0, &frame, false);
        }
        // The trigger skips 11 samples, leaving a window of 117, which spans
        // 116 of the 128 intervals the partial's cycles are counted over.
        let span = 116.0 / 128.0;
        assert!((trace.partials[0][0] - 5.0 * span).abs() < 0.01);
        // And it starts 11 samples in.
        let expected = std::f32::consts::TAU * 5.0 * 11.0 / 128.0;
        assert!((trace.partials[0][2] - expected).abs() < 0.01);
    }

    #[test]
    fn fades_the_afterglow_at_the_same_rate_at_any_frame_rate() {
        // Two frames at 120 Hz keep as much as one at 60 Hz.
        assert!((phosphor_keep(1.0 / 120.0).powi(2) - phosphor_keep(1.0 / 60.0)).abs() < 1e-6);
        assert!((phosphor_keep(PHOSPHOR_SECONDS) - (-1.0_f32).exp()).abs() < 1e-6);
        assert!((phosphor_keep(0.0) - 1.0).abs() < f32::EPSILON);
        assert!((phosphor_keep(-1.0) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn builds_a_repeating_trace_up_and_leaves_a_wandering_one_faint() {
        // Glow at one pixel after a second of frames, mixed in as the scene
        // does.
        let glow_after = |hit_every: usize| {
            let mut glow = 0.0;
            for frame in 0..60 {
                let beam = if frame % hit_every == 0 { 1.0 } else { 0.0 };
                let keep = phosphor_keep(1.0 / 60.0);
                glow = beam * (1.0 - keep) + glow * keep;
            }
            glow
        };
        assert!(glow_after(1) > 0.99);
        assert!(glow_after(8) < 0.35);
    }

    #[test]
    fn looks_turn_into_each_other_and_always_add_up_to_one() {
        let mut motion = Motion::default();
        assert_eq!(motion.variants, [1.0, 0.0, 0.0]);
        motion.set_look(1, false);
        let frame = Frame::default();
        motion.update(0.6, &frame);
        let [a, b, c] = motion.variants;
        assert!(a > 0.0 && b > 0.0 && c.abs() < f32::EPSILON);
        assert!((a + b - 1.0).abs() < 1e-5);
        motion.update(1.0, &frame);
        assert_eq!(motion.variants, [0.0, 1.0, 0.0]);
        motion.set_look(2, true);
        assert_eq!(motion.variants, [0.0, 0.0, 1.0]);
        // The classic look holds the bands apart for the look after it.
        motion.update(0.1, &frame);
        assert!((motion.trace.spread - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_look_picked_during_a_change_starts_from_what_shows() {
        let mut motion = Motion::default();
        let frame = playing();
        let moved = |a: [f32; 3], b: [f32; 3]| {
            a.iter()
                .zip(&b)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max)
        };
        motion.set_look(1, false);
        for _ in 0..18 {
            motion.update(1.0 / 60.0, &frame);
        }
        let before = motion.variants;
        assert!(before[0] > 0.5 && before[1] > 0.05);
        // The same look again carries on with the change.
        motion.set_look(1, false);
        assert_eq!(motion.variants, before);
        motion.set_look(2, false);
        assert_eq!(motion.variants, before);
        let mut last = before;
        for _ in 0..90 {
            motion.update(1.0 / 60.0, &frame);
            let v = motion.variants;
            assert!((v.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            assert!(moved(v, last) < 0.05);
            last = v;
        }
        assert_eq!(last, [0.0, 0.0, 1.0]);
    }
}
