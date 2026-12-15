//! Real-time two-deck drop-anchored mixer with LR4 isolators, vocal-aware Mid
//! ducking, click-free micro-nudge/bar-offset crossfading, and soft limiting.

use std::sync::Arc;

use overtone_model::{DeckSide, DoubleEqPreset, DoubleLiveControls};

use super::dsp::{DeckGains, SoftLimiter, ThreeBandIsolator, db_to_linear};

/// Canonical internal sample rate for Quick Double deck buffers (`48 kHz`).
pub const CANONICAL_SAMPLE_RATE: u32 = 48_000;
/// Vocal activity threshold (`0.0..=1.0`) above which a deck counts as having active vocals.
pub const VOCAL_ACTIVE_THRESHOLD: f32 = 0.30;

/// Decoded (and for Deck B, time-stretched) in-memory audio and curve data for one deck.
#[derive(Debug, Clone)]
pub struct DoubleDeckAudio {
    /// Interleaved stereo `f32` samples at [`DoubleSession::sample_rate`].
    pub samples: Arc<Vec<f32>>,
    /// Stereo frame index inside `samples` corresponding to the deck's drop anchor.
    pub anchor_frame: usize,
    /// Pre-isolator loudness trim linear gain (`10^(trim_db / 20)`).
    pub trim_gain: f32,
    /// Optional `0.0..=1.0` vocal activity sampled every `curve_step_frames` from frame `0`
    /// of `samples`. Empty when the track has no `MusicMap`.
    pub vocal_curve: Arc<Vec<f32>>,
}

impl DoubleDeckAudio {
    pub fn total_frames(&self) -> usize {
        self.samples.len() / 2
    }

    #[inline]
    fn sample_at(&self, frame_idx: isize) -> (f32, f32) {
        if frame_idx < 0 {
            return (0.0, 0.0);
        }
        let idx = frame_idx.unsigned_abs();
        let base = idx.saturating_mul(2);
        if base + 1 >= self.samples.len() {
            (0.0, 0.0)
        } else {
            (self.samples[base], self.samples[base + 1])
        }
    }

    #[inline]
    fn sample_lerp(&self, frame_pos: f64) -> (f32, f32) {
        if frame_pos < 0.0 {
            return (0.0, 0.0);
        }
        #[allow(clippy::cast_possible_truncation)]
        let idx = frame_pos.floor() as isize;
        #[allow(clippy::cast_possible_truncation)]
        let frac = (frame_pos - frame_pos.floor()) as f32;
        let (l0, r0) = self.sample_at(idx);
        if frac <= 1e-6 {
            return (l0, r0);
        }
        let (l1, r1) = self.sample_at(idx + 1);
        (l0 + frac * (l1 - l0), r0 + frac * (r1 - r0))
    }

    #[inline]
    fn vocal_at(&self, frame_idx: isize, step_frames: usize) -> f32 {
        if self.vocal_curve.is_empty() || frame_idx < 0 || step_frames == 0 {
            return 0.0;
        }
        let bucket = (frame_idx.unsigned_abs() / step_frames).min(self.vocal_curve.len() - 1);
        self.vocal_curve[bucket]
    }
}

/// Immutable prepared buffers and timeline geometry handed to [`DoubleMixer`] or
/// [`crate::PlaybackEngine::load_double`].
#[derive(Debug, Clone)]
pub struct DoubleSession {
    pub sample_rate: u32,
    pub timeline_frames: usize,
    pub drop_frame: usize,
    pub bar_frames: usize,
    pub curve_step_frames: usize,
    pub deck_a: DoubleDeckAudio,
    pub deck_b: DoubleDeckAudio,
    pub initial_controls: DoubleLiveControls,
}

impl DoubleSession {
    pub fn duration_sec(&self) -> f64 {
        self.timeline_frames as f64 / f64::from(self.sample_rate.max(1))
    }

    pub fn drop_sec(&self) -> f64 {
        self.drop_frame as f64 / f64::from(self.sample_rate.max(1))
    }
}

/// Stateful stereo mixer rendering [`DoubleSession`] at an arbitrary output device rate.
#[derive(Debug, Clone)]
pub struct DoubleMixer {
    session: DoubleSession,
    out_sr: u32,
    /// Current playback cursor in *output* device stereo frames (`0..out_total_frames`).
    out_cursor: u64,
    out_total_frames: u64,
    controls: DoubleLiveControls,
    iso_a: ThreeBandIsolator,
    iso_b: ThreeBandIsolator,
    limiter: SoftLimiter,
    /// Smoothed vocal-ducking Mid multiplier (`0.668..=1.0`, ~250 ms time constant) per deck.
    vocal_duck_a: f32,
    vocal_duck_b: f32,
    vocal_duck_alpha: f32,
    /// Active Deck B offset in `session.sample_rate` frames (`bar_offset * bar + nudge`).
    active_shift_b: isize,
    /// Previous Deck B offset during an 8 ms click-free nudge/bar jump crossfade.
    prev_shift_b: isize,
    xfade_remaining: usize,
    xfade_total: usize,
}

impl DoubleMixer {
    pub fn new(session: DoubleSession, out_sample_rate: u32) -> Self {
        let out_sr = out_sample_rate.max(8_000);
        let src_sr = session.sample_rate.max(8_000);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let out_total_frames = ((session.timeline_frames as f64) * f64::from(out_sr)
            / f64::from(src_sr))
        .round() as u64;
        let controls = session.initial_controls;
        let shift = compute_shift_frames(&session, controls);
        #[allow(clippy::cast_possible_truncation)]
        let vocal_duck_alpha = (1.0 - (-1.0 / (0.250 * f64::from(out_sr))).exp()) as f32;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let xfade_total = ((0.008 * f64::from(out_sr)).round() as usize).max(32);

        let mut mixer = Self {
            session,
            out_sr,
            out_cursor: 0,
            out_total_frames,
            controls,
            iso_a: ThreeBandIsolator::new(out_sr),
            iso_b: ThreeBandIsolator::new(out_sr),
            limiter: SoftLimiter::new(out_sr),
            vocal_duck_a: 1.0,
            vocal_duck_b: 1.0,
            vocal_duck_alpha,
            active_shift_b: shift,
            prev_shift_b: shift,
            xfade_remaining: 0,
            xfade_total,
        };
        mixer.reset_dsp_at_cursor();
        mixer
    }

    pub fn session(&self) -> &DoubleSession {
        &self.session
    }

    pub fn controls(&self) -> DoubleLiveControls {
        self.controls
    }

    pub fn output_sample_rate(&self) -> u32 {
        self.out_sr
    }

    pub fn total_output_frames(&self) -> u64 {
        self.out_total_frames
    }

    pub fn cursor_output_frames(&self) -> u64 {
        self.out_cursor
    }

    pub fn is_finished(&self) -> bool {
        self.out_cursor >= self.out_total_frames
    }

    /// Reconfigures output sample rate (e.g. on CoreAudio device hot-swap),
    /// preserving the exact timeline playback position.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn set_output_sample_rate(&mut self, new_sr: u32) {
        let new_sr = new_sr.max(8_000);
        if new_sr == self.out_sr {
            return;
        }
        let sec = self.out_cursor as f64 / f64::from(self.out_sr);
        self.out_sr = new_sr;
        let out_total = ((self.session.timeline_frames as f64) * f64::from(new_sr)
            / f64::from(self.session.sample_rate.max(1)))
        .round() as u64;
        self.out_total_frames = out_total;
        self.iso_a = ThreeBandIsolator::new(new_sr);
        self.iso_b = ThreeBandIsolator::new(new_sr);
        self.limiter = SoftLimiter::new(new_sr);
        self.vocal_duck_alpha = (1.0 - (-1.0 / (0.250 * f64::from(new_sr))).exp()) as f32;
        self.xfade_total = ((0.008 * f64::from(new_sr)).round() as usize).max(32);
        let new_cursor = ((sec * f64::from(new_sr)).round() as u64).min(out_total);
        self.seek_output_frame(new_cursor);
    }

    /// Seeks to `out_frame` (in `out_sample_rate` frames) and resets isolator/limiter states.
    pub fn seek_output_frame(&mut self, out_frame: u64) {
        self.out_cursor = out_frame.min(self.out_total_frames);
        self.xfade_remaining = 0;
        self.prev_shift_b = self.active_shift_b;
        self.reset_dsp_at_cursor();
    }

    /// Updates live EQ/solo/nudge/bar-offset controls without interrupting playback.
    pub fn set_controls(&mut self, next: DoubleLiveControls) {
        let new_shift = compute_shift_frames(&self.session, next);
        if new_shift != self.active_shift_b {
            self.prev_shift_b = self.active_shift_b;
            self.active_shift_b = new_shift;
            self.xfade_remaining = self.xfade_total;
        }
        self.controls = next;
    }

    fn reset_dsp_at_cursor(&mut self) {
        let src_frame = self.out_to_src_frame(self.out_cursor);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let t_src = src_frame.round().max(0.0) as usize;
        let (ga, gb) = self.target_gains_at(t_src, 1.0, 1.0);
        self.iso_a.reset(ga);
        self.iso_b.reset(gb);
        self.limiter.reset();
        self.vocal_duck_a = 1.0;
        self.vocal_duck_b = 1.0;
    }

    #[inline]
    fn out_to_src_frame(&self, out_frame: u64) -> f64 {
        (out_frame as f64) * f64::from(self.session.sample_rate) / f64::from(self.out_sr)
    }

    /// Renders up to `max_frames` stereo frames, appending interleaved `(L, R)` samples to `out`.
    /// Returns the number of stereo frames written.
    pub fn render_frames(&mut self, max_frames: usize, out: &mut Vec<f32>) -> usize {
        if self.out_cursor >= self.out_total_frames || max_frames == 0 {
            return 0;
        }
        let remaining =
            usize::try_from(self.out_total_frames - self.out_cursor).unwrap_or(usize::MAX);
        let count = max_frames.min(remaining);
        out.reserve(count * 2);

        let same_rate = self.out_sr == self.session.sample_rate;
        let drop_isize = isize::try_from(self.session.drop_frame).unwrap_or(isize::MAX);
        let anchor_a = isize::try_from(self.session.deck_a.anchor_frame).unwrap_or(0);
        let anchor_b = isize::try_from(self.session.deck_b.anchor_frame).unwrap_or(0);
        let step_frames = self.session.curve_step_frames.max(1);
        let duck_target = db_to_linear(-3.5);

        for _ in 0..count {
            let src_pos = self.out_to_src_frame(self.out_cursor);
            #[allow(clippy::cast_possible_truncation)]
            let src_idx = src_pos.round() as isize;
            let rel_from_drop = src_idx - drop_isize;

            let idx_a = anchor_a + rel_from_drop;
            let idx_b = anchor_b + rel_from_drop - self.active_shift_b;

            let (raw_al, raw_ar, raw_bl, raw_br) = if same_rate {
                let (al, ar) = self.session.deck_a.sample_at(idx_a);
                let (mut bl, mut br) = self.session.deck_b.sample_at(idx_b);
                if self.xfade_remaining > 0 {
                    let prev_idx_b = anchor_b + rel_from_drop - self.prev_shift_b;
                    let (pl, pr) = self.session.deck_b.sample_at(prev_idx_b);
                    let w_prev = self.xfade_remaining as f32 / self.xfade_total as f32;
                    let w_new = 1.0 - w_prev;
                    bl = pl * w_prev + bl * w_new;
                    br = pr * w_prev + br * w_new;
                    self.xfade_remaining -= 1;
                }
                (al, ar, bl, br)
            } else {
                let rel_f64 = src_pos - self.session.drop_frame as f64;
                let (al, ar) = self.session.deck_a.sample_lerp(anchor_a as f64 + rel_f64);
                let pos_b = anchor_b as f64 + rel_f64 - self.active_shift_b as f64;
                let (mut bl, mut br) = self.session.deck_b.sample_lerp(pos_b);
                if self.xfade_remaining > 0 {
                    let prev_pos_b = anchor_b as f64 + rel_f64 - self.prev_shift_b as f64;
                    let (pl, pr) = self.session.deck_b.sample_lerp(prev_pos_b);
                    let w_prev = self.xfade_remaining as f32 / self.xfade_total as f32;
                    let w_new = 1.0 - w_prev;
                    bl = pl * w_prev + bl * w_new;
                    br = pr * w_prev + br * w_new;
                    self.xfade_remaining -= 1;
                }
                (al, ar, bl, br)
            };

            // Update 250 ms smoothed vocal-aware Mid ducking multipliers.
            let (target_duck_a, target_duck_b) =
                if self.controls.eq_preset == DoubleEqPreset::VocalAware {
                    let va = self.session.deck_a.vocal_at(idx_a, step_frames);
                    let vb = self.session.deck_b.vocal_at(idx_b, step_frames);
                    let a_active = va > VOCAL_ACTIVE_THRESHOLD;
                    let b_active = vb > VOCAL_ACTIVE_THRESHOLD;
                    match (a_active, b_active) {
                        (true, false) => (1.0, duck_target),
                        (false, true) => (duck_target, 1.0),
                        _ => (1.0, 1.0),
                    }
                } else {
                    (1.0, 1.0)
                };
            self.vocal_duck_a += self.vocal_duck_alpha * (target_duck_a - self.vocal_duck_a);
            self.vocal_duck_b += self.vocal_duck_alpha * (target_duck_b - self.vocal_duck_b);

            #[allow(clippy::cast_sign_loss)]
            let t_src = src_idx.max(0) as usize;
            let (gains_a, gains_b) =
                self.target_gains_at(t_src, self.vocal_duck_a, self.vocal_duck_b);

            let (eq_al, eq_ar) = self.iso_a.process_frame(raw_al, raw_ar, gains_a);
            let (eq_bl, eq_br) = self.iso_b.process_frame(raw_bl, raw_br, gains_b);

            let (lim_l, lim_r) = self.limiter.process_frame(eq_al + eq_bl, eq_ar + eq_br);
            out.push(lim_l);
            out.push(lim_r);

            self.out_cursor += 1;
        }

        count
    }

    #[inline]
    fn target_gains_at(
        &self,
        t_src: usize,
        vocal_duck_a: f32,
        vocal_duck_b: f32,
    ) -> (DeckGains, DeckGains) {
        let trim_a = self.session.deck_a.trim_gain;
        let trim_b = self.session.deck_b.trim_gain;

        if let Some(solo) = self.controls.solo {
            return match solo {
                DeckSide::A => (
                    DeckGains {
                        fader: trim_a,
                        ..DeckGains::default()
                    },
                    DeckGains {
                        fader: 0.0,
                        ..DeckGains::default()
                    },
                ),
                DeckSide::B => (
                    DeckGains {
                        fader: 0.0,
                        ..DeckGains::default()
                    },
                    DeckGains {
                        fader: trim_b,
                        ..DeckGains::default()
                    },
                ),
            };
        }

        let drop = self.session.drop_frame;
        let bar = self.session.bar_frames.max(1);

        match self.controls.eq_preset {
            DoubleEqPreset::BassSwap | DoubleEqPreset::VocalAware => {
                if t_src < drop {
                    // Pre-roll: Deck A plays full; Deck B fades Mids/Highs in over the last 8 bars with Low killed.
                    let fade_bars = 8 * bar;
                    let fade_start = drop.saturating_sub(fade_bars);
                    let fade_span = (drop - fade_start).max(1);
                    let progress = if t_src <= fade_start {
                        0.0
                    } else {
                        ((t_src - fade_start) as f32 / fade_span as f32).clamp(0.0, 1.0)
                    };
                    let ga = DeckGains {
                        low: 1.0,
                        mid: vocal_duck_a,
                        high: 1.0,
                        fader: trim_a,
                    };
                    let gb = DeckGains {
                        low: 0.0,
                        mid: 0.80 * vocal_duck_b,
                        high: 0.90,
                        fader: trim_b * progress,
                    };
                    (ga, gb)
                } else {
                    // Drop & post-drop: active bass owner holds 100% Low; secondary deck kills Low and dips Mid -2.5 dB.
                    let sec_mid = db_to_linear(-2.5);
                    let sec_high = db_to_linear(-1.0);
                    let vocal_mode = self.controls.eq_preset == DoubleEqPreset::VocalAware;
                    match self.controls.bass_owner {
                        DeckSide::A => {
                            let b_mid = if vocal_mode && vocal_duck_a < 0.95 {
                                // Deck B has solo vocals -> restore its Mid presence.
                                1.0
                            } else {
                                sec_mid.min(vocal_duck_b)
                            };
                            (
                                DeckGains {
                                    low: 1.0,
                                    mid: vocal_duck_a,
                                    high: 1.0,
                                    fader: trim_a,
                                },
                                DeckGains {
                                    low: 0.0,
                                    mid: b_mid,
                                    high: sec_high,
                                    fader: trim_b,
                                },
                            )
                        }
                        DeckSide::B => {
                            let a_mid = if vocal_mode && vocal_duck_b < 0.95 {
                                1.0
                            } else {
                                sec_mid.min(vocal_duck_a)
                            };
                            (
                                DeckGains {
                                    low: 0.0,
                                    mid: a_mid,
                                    high: sec_high,
                                    fader: trim_a,
                                },
                                DeckGains {
                                    low: 1.0,
                                    mid: vocal_duck_b,
                                    high: 1.0,
                                    fader: trim_b,
                                },
                            )
                        }
                    }
                }
            }
            DoubleEqPreset::DropSwap => {
                if t_src < drop {
                    // Sequential transition buildup: Deck A leads, easing Low over last 2 bars while Deck B teases Mids/Highs over last 4 bars.
                    let tease_start = drop.saturating_sub(4 * bar);
                    let tease_span = (drop - tease_start).max(1);
                    let b_tease = if t_src <= tease_start {
                        0.0
                    } else {
                        ((t_src - tease_start) as f32 / tease_span as f32).clamp(0.0, 1.0)
                    };
                    let ease_start = drop.saturating_sub(2 * bar);
                    let ease_span = (drop - ease_start).max(1);
                    let a_low = if t_src <= ease_start {
                        1.0
                    } else {
                        1.0 - 0.35
                            * ((t_src - ease_start) as f32 / ease_span as f32).clamp(0.0, 1.0)
                    };
                    (
                        DeckGains {
                            low: a_low,
                            mid: 1.0,
                            high: 1.0,
                            fader: trim_a,
                        },
                        DeckGains {
                            low: 0.0,
                            mid: 0.75,
                            high: 0.85,
                            fader: trim_b * 0.55 * b_tease,
                        },
                    )
                } else {
                    // Clean cut on the drop downbeat: Deck A fades out over ~30 ms while Deck B lands full-range.
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let cut_frames =
                        ((0.030 * f64::from(self.session.sample_rate)).round() as usize).max(1);
                    let past = t_src - drop;
                    let a_fade = if past >= cut_frames {
                        0.0
                    } else {
                        1.0 - (past as f32 / cut_frames as f32)
                    };
                    (
                        DeckGains {
                            low: 0.0,
                            mid: 1.0,
                            high: 1.0,
                            fader: trim_a * a_fade,
                        },
                        DeckGains {
                            low: 1.0,
                            mid: 1.0,
                            high: 1.0,
                            fader: trim_b,
                        },
                    )
                }
            }
        }
    }
}

fn compute_shift_frames(session: &DoubleSession, controls: DoubleLiveControls) -> isize {
    let bar = isize::try_from(session.bar_frames).unwrap_or(0);
    let bar_shift = (controls.bar_offset_b as isize).saturating_mul(bar);
    #[allow(clippy::cast_possible_truncation)]
    let nudge_shift =
        (f64::from(controls.nudge_ms) / 1000.0 * f64::from(session.sample_rate)).round() as isize;
    bar_shift.saturating_add(nudge_shift)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;
    use crate::double::align::micro_align_offset_ms;

    fn make_session(samples_a: Vec<f32>, samples_b: Vec<f32>, drop_frame: usize) -> DoubleSession {
        let frames = samples_a.len() / 2;
        DoubleSession {
            sample_rate: 48_000,
            timeline_frames: frames,
            drop_frame,
            bar_frames: 48_000,
            curve_step_frames: 4_800,
            deck_a: DoubleDeckAudio {
                samples: Arc::new(samples_a),
                anchor_frame: drop_frame,
                trim_gain: 1.0,
                vocal_curve: Arc::new(Vec::new()),
            },
            deck_b: DoubleDeckAudio {
                samples: Arc::new(samples_b),
                anchor_frame: drop_frame,
                trim_gain: 1.0,
                vocal_curve: Arc::new(Vec::new()),
            },
            initial_controls: DoubleLiveControls::default(),
        }
    }

    #[test]
    fn micro_align_nudge_locks_deck_b_kicks_onto_deck_a_in_mixer() {
        let sr = 48_000_u32;
        let frames = sr as usize * 4;
        let mut a = vec![0.0_f32; frames * 2];
        let mut b = vec![0.0_f32; frames * 2];

        // Put sharp sub-bass kicks on Deck A at 1.0 s and 2.0 s, and on Deck B 16 ms LATE (1.016 s, 2.016 s).
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let delay_frames = (0.016 * f64::from(sr)).round() as usize;
        for beat_sec in [1_usize, 2, 3] {
            let fa = beat_sec * sr as usize;
            let fb = fa + delay_frames;
            for k in 0..2400 {
                let dt = k as f64 / f64::from(sr);
                #[allow(clippy::cast_possible_truncation)]
                let kick = (0.6 * (-dt * 25.0).exp() * (TAU * 65.0 * dt).sin()) as f32;
                a[(fa + k) * 2] = kick;
                a[(fa + k) * 2 + 1] = kick;
                b[(fb + k) * 2] = kick;
                b[(fb + k) * 2 + 1] = kick;
            }
        }

        let nudge_ms = micro_align_offset_ms(&a[sr as usize * 2..], &b[sr as usize * 2..], sr);
        assert!((nudge_ms - (-16.0)).abs() <= 1.0, "got {nudge_ms}");

        let mut session = make_session(a, b, sr as usize);
        session.initial_controls = DoubleLiveControls {
            solo: Some(DeckSide::B),
            nudge_ms,
            ..DoubleLiveControls::default()
        };
        let mut mixer = DoubleMixer::new(session, sr);
        let mut out = Vec::new();
        mixer.render_frames(frames, &mut out);

        // With Deck B soloed and nudged by `nudge_ms`, Deck B's first kick peak must now start right around 1.0 s!
        let window_start = sr as usize - 200;
        let window_end = sr as usize + 1200;
        let first_onset = (window_start..window_end)
            .find(|&f| out[f * 2].abs() > 0.15)
            .expect("onset near 1.0s");
        let onset_err_ms = (first_onset as f64 - f64::from(sr)) * 1000.0 / f64::from(sr);
        assert!(
            onset_err_ms.abs() < 6.0,
            "kick onset at {first_onset} ({onset_err_ms:.2} ms from 1.0s)"
        );
    }

    #[test]
    fn bass_swap_and_solo_controls_route_sub_bass_to_selected_deck() {
        let sr = 48_000_u32;
        let frames = sr as usize * 2;
        // Deck A = 55 Hz sub-bass; Deck B = silence.
        let sub_a: Vec<f32> = (0..frames)
            .flat_map(|n| {
                #[allow(clippy::cast_possible_truncation)]
                let s = (0.5 * (TAU * 55.0 * n as f64 / f64::from(sr)).sin()) as f32;
                [s, s]
            })
            .collect();
        let silent_b = vec![0.0_f32; frames * 2];

        let mut session = make_session(sub_a, silent_b, 0);
        // Bass owner = A -> sub-bass comes through at full power.
        session.initial_controls.bass_owner = DeckSide::A;
        let mut mixer_a = DoubleMixer::new(session.clone(), sr);
        let mut out_a = Vec::new();
        mixer_a.render_frames(frames, &mut out_a);
        let rms_a: f32 = (out_a[sr as usize * 2..].iter().map(|s| s * s).sum::<f32>()
            / (sr as f32 * 2.0))
            .sqrt();

        // Flip bass owner to B -> Deck A's 55 Hz sub-bass is killed by the LR4 Low isolator!
        session.initial_controls.bass_owner = DeckSide::B;
        let mut mixer_b = DoubleMixer::new(session, sr);
        let mut out_b = Vec::new();
        mixer_b.render_frames(frames, &mut out_b);
        let rms_b: f32 = (out_b[sr as usize * 2..].iter().map(|s| s * s).sum::<f32>()
            / (sr as f32 * 2.0))
            .sqrt();

        assert!(
            rms_a > 0.30,
            "expected full sub-bass with owner A, got {rms_a}"
        );
        assert!(
            rms_b < 0.01,
            "expected killed sub-bass with owner B, got {rms_b}"
        );
    }
}
