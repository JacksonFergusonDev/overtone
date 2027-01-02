//! Real-time two-deck drop-anchored mixer with LR4 isolators, TPT SVF filters,
//! beat-synced stereo ping-pong echo, Dattorro plate reverb, transition automation,
//! click-free micro-nudge/bar-offset crossfading, and soft limiting.

use std::sync::Arc;

use overtone_model::DoubleLiveControls;

use super::dsp::{DeckGains, SoftLimiter, ThreeBandIsolator};
use super::fx::{BeatSyncedEcho, DattorroPlate, StereoTptSvf, echo_delay_sec};
use super::platter::DeckSource;
use super::skip::LiveMix;
#[cfg(test)]
use super::transition::TransitionFrameTarget;
pub use super::transition::VOCAL_ACTIVE_THRESHOLD;
use super::varispeed;

/// Platter speed below which a deck's output fades out, as a stopped record makes no sound.
const PLATTER_MUTE_SPEED: f32 = 0.08;

/// Canonical internal sample rate for Quick Double deck buffers (`48 kHz`).
pub const CANONICAL_SAMPLE_RATE: u32 = 48_000;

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

    /// Reads the deck where its platter or loop has it. `normal_pos` is where it would read
    /// playing normally, and `rate` is source frames per output frame at normal speed.
    fn sample_moved(
        &self,
        normal_pos: f64,
        source: DeckSource,
        bar_frames: f64,
        rate: f64,
    ) -> (f32, f32) {
        let pos = normal_pos + source.offset_bars * bar_frames;
        if source.speed.to_bits() != 1.0_f32.to_bits() {
            // Eased, because a corner here ticks each time a backspin reverses.
            let level = (source.speed.abs() / PLATTER_MUTE_SPEED).min(1.0);
            let gain = level * level * (3.0 - 2.0 * level);
            let (l, r) = varispeed::read(&self.samples, pos, f64::from(source.speed) * rate);
            return (l * gain, r * gain);
        }
        // A loop plays at normal speed, so whole frames stay untouched as they do elsewhere.
        let read = |pos: f64| {
            if rate.to_bits() == 1.0_f64.to_bits() {
                #[allow(clippy::cast_possible_truncation)]
                let idx = pos.round() as isize;
                self.sample_at(idx)
            } else {
                self.sample_lerp(pos)
            }
        };
        let (mut l, mut r) = read(pos);
        if source.splice_gain > 0.0 {
            let (pl, pr) = read(normal_pos + source.splice_offset_bars * bar_frames);
            l += source.splice_gain * (pl - l);
            r += source.splice_gain * (pr - r);
        }
        (l, r)
    }

    #[inline]
    fn vocal_at(&self, frame_idx: isize, step_frames: usize) -> f32 {
        vocal_at(&self.vocal_curve, frame_idx, step_frames)
    }
}

/// The vocal activity at a frame of a deck's samples, sampled every `step_frames`.
#[inline]
pub(super) fn vocal_at(curve: &[f32], frame_idx: isize, step_frames: usize) -> f32 {
    if curve.is_empty() || frame_idx < 0 || step_frames == 0 {
        return 0.0;
    }
    curve[(frame_idx.unsigned_abs() / step_frames).min(curve.len() - 1)]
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
    /// How much faster Deck B plays than its file to match Deck A's tempo
    /// (`1.0` is unchanged).
    pub tempo_ratio_b: f64,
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

    /// `controls` as the mixer and the deck view follow them on this timeline.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn live_mix(&self, controls: DoubleLiveControls) -> LiveMix {
        let bars = |frames: usize| (frames as f64 / self.bar_frames.max(1) as f64).round() as u32;
        LiveMix::resolve(
            controls,
            bars(self.drop_frame),
            bars(self.timeline_frames.saturating_sub(self.drop_frame)),
        )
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
    controls: LiveMix,
    iso_a: ThreeBandIsolator,
    iso_b: ThreeBandIsolator,
    svf_a: StereoTptSvf,
    svf_b: StereoTptSvf,
    echo: BeatSyncedEcho,
    reverb: DattorroPlate,
    limiter: SoftLimiter,
    /// ~6 ms 1-pole smoothing coefficient for faders and FX sends.
    smooth_alpha: f32,
    cur_fader_a: f32,
    cur_fader_b: f32,
    cur_echo_a: f32,
    cur_echo_b: f32,
    cur_reverb_a: f32,
    cur_reverb_b: f32,
    /// Active Deck B offset in `session.sample_rate` frames (`bar_offset * bar + nudge`).
    active_shift_b: isize,
    /// Previous Deck B offset during an 8 ms click-free nudge/bar jump crossfade.
    prev_shift_b: isize,
    xfade_remaining: usize,
    xfade_total: usize,
    /// The controls that place Deck A's platter or loop, and the ones it is crossfading
    /// away from. They trail [`Self::controls`] while an earlier crossfade finishes.
    source_a: LiveMix,
    prev_source_a: LiveMix,
    /// Frames left of the [`Self::xfade_total`] crossfade after Deck A's position jumped.
    xfade_a_remaining: usize,
    /// What the latest frame was mixed with, for tests to compare against.
    #[cfg(test)]
    last_target: Option<TransitionFrameTarget>,
}

impl DoubleMixer {
    pub fn new(session: DoubleSession, out_sample_rate: u32) -> Self {
        let out_sr = out_sample_rate.max(8_000);
        let src_sr = session.sample_rate.max(8_000);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let out_total_frames = ((session.timeline_frames as f64) * f64::from(out_sr)
            / f64::from(src_sr))
        .round() as u64;
        let controls = session.live_mix(session.initial_controls);
        let shift =
            compute_shift_frames(session.bar_frames, session.sample_rate, controls.controls());
        #[allow(clippy::cast_possible_truncation)]
        let smooth_alpha = (1.0 - (-1.0 / (0.006 * f64::from(out_sr))).exp()) as f32;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let xfade_total = ((0.008 * f64::from(out_sr)).round() as usize).max(32);

        varispeed::prepare();

        let mut mixer = Self {
            session,
            out_sr,
            out_cursor: 0,
            out_total_frames,
            controls,
            iso_a: ThreeBandIsolator::new(out_sr),
            iso_b: ThreeBandIsolator::new(out_sr),
            svf_a: StereoTptSvf::new(out_sr),
            svf_b: StereoTptSvf::new(out_sr),
            echo: BeatSyncedEcho::new(out_sr),
            reverb: DattorroPlate::new(out_sr),
            limiter: SoftLimiter::new(out_sr),
            smooth_alpha,
            cur_fader_a: 1.0,
            cur_fader_b: 0.0,
            cur_echo_a: 0.0,
            cur_echo_b: 0.0,
            cur_reverb_a: 0.0,
            cur_reverb_b: 0.0,
            active_shift_b: shift,
            prev_shift_b: shift,
            xfade_remaining: 0,
            xfade_total,
            source_a: controls,
            prev_source_a: controls,
            xfade_a_remaining: 0,
            #[cfg(test)]
            last_target: None,
        };
        mixer.reset_dsp_at_cursor();
        mixer
    }

    pub fn session(&self) -> &DoubleSession {
        &self.session
    }

    pub fn controls(&self) -> DoubleLiveControls {
        self.controls.controls()
    }

    /// Mixes with holds that [`LiveMix::resolve`] may refuse, from the next seek.
    #[cfg(test)]
    pub(super) fn set_mix(&mut self, mix: LiveMix) {
        self.controls = mix;
    }

    /// The controls with the move to leave out worked out, for the deck view.
    pub fn live_mix(&self) -> LiveMix {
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
        self.svf_a.set_sample_rate(new_sr);
        self.svf_b.set_sample_rate(new_sr);
        self.echo.set_sample_rate(new_sr);
        self.reverb.set_sample_rate(new_sr);
        self.limiter = SoftLimiter::new(new_sr);
        self.smooth_alpha = (1.0 - (-1.0 / (0.006 * f64::from(new_sr))).exp()) as f32;
        self.xfade_total = ((0.008 * f64::from(new_sr)).round() as usize).max(32);
        let new_cursor = ((sec * f64::from(new_sr)).round() as u64).min(out_total);
        self.seek_output_frame(new_cursor);
    }

    /// Seeks to `out_frame` (in `out_sample_rate` frames) and resets isolator, filter,
    /// echo, reverb, and limiter states so seeking never bleeds stale tails.
    pub fn seek_output_frame(&mut self, out_frame: u64) {
        self.out_cursor = out_frame.min(self.out_total_frames);
        self.xfade_remaining = 0;
        self.prev_shift_b = self.active_shift_b;
        self.source_a = self.controls;
        self.xfade_a_remaining = 0;
        self.reset_dsp_at_cursor();
    }

    /// Updates live transition/bass-owner/solo/nudge/bar-offset controls without interrupting playback.
    pub fn set_controls(&mut self, next: DoubleLiveControls) {
        let mix = self.session.live_mix(next);
        let next = mix.controls();
        let new_shift =
            compute_shift_frames(self.session.bar_frames, self.session.sample_rate, next);
        if new_shift != self.active_shift_b {
            self.prev_shift_b = self.active_shift_b;
            self.active_shift_b = new_shift;
            self.xfade_remaining = self.xfade_total;
        }
        self.controls = mix;
        if self.xfade_a_remaining == 0 {
            self.follow_source_controls();
        }
    }

    /// Where `mix` has Deck A's platter or loop at `src_pos`.
    #[inline]
    fn source_at(&self, mix: &LiveMix, src_pos: f64) -> DeckSource {
        let bar_frames = self.session.bar_frames.max(1) as f64;
        #[allow(clippy::cast_possible_truncation)]
        let bar_sec = self.bar_sec_f64() as f32;
        mix.deck_a_source(
            (src_pos - self.session.drop_frame as f64) / bar_frames,
            bar_sec,
        )
    }

    /// Moves Deck A over to the current controls, crossfading if that makes it jump.
    fn follow_source_controls(&mut self) {
        let src_pos = self.out_to_src_frame(self.out_cursor);
        if self.source_at(&self.source_a, src_pos) != self.source_at(&self.controls, src_pos) {
            self.prev_source_a = self.source_a;
            self.xfade_a_remaining = self.xfade_total;
        }
        self.source_a = self.controls;
    }

    fn reset_dsp_at_cursor(&mut self) {
        let src_pos = self.out_to_src_frame(self.out_cursor);
        let target = self.evaluate_at(src_pos, 0.0, 0.0);
        self.iso_a.reset(DeckGains {
            low: target.deck_a.low,
            mid: target.deck_a.mid,
            high: target.deck_a.high,
            fader: 1.0,
        });
        self.iso_b.reset(DeckGains {
            low: target.deck_b.low,
            mid: target.deck_b.mid,
            high: target.deck_b.high,
            fader: 1.0,
        });
        self.svf_a.reset();
        self.svf_b.reset();
        self.echo.reset();
        self.reverb.reset();
        self.limiter.reset();
        self.cur_fader_a = target.deck_a.fader;
        self.cur_fader_b = target.deck_b.fader;
        self.cur_echo_a = target.deck_a.echo_send;
        self.cur_echo_b = target.deck_b.echo_send;
        self.cur_reverb_a = target.deck_a.reverb_send;
        self.cur_reverb_b = target.deck_b.reverb_send;
    }

    #[inline]
    fn out_to_src_frame(&self, out_frame: u64) -> f64 {
        (out_frame as f64) * f64::from(self.session.sample_rate) / f64::from(self.out_sr)
    }

    #[inline]
    fn bar_sec_f64(&self) -> f64 {
        self.session.bar_frames.max(1) as f64 / f64::from(self.session.sample_rate.max(1))
    }

    #[inline]
    fn evaluate_at(
        &self,
        src_pos: f64,
        vocal_a: f32,
        vocal_b: f32,
    ) -> super::transition::TransitionFrameTarget {
        let bar_frames = self.session.bar_frames.max(1) as f64;
        #[allow(clippy::cast_possible_truncation)]
        let bar_rel = ((src_pos - self.session.drop_frame as f64) / bar_frames) as f32;
        #[allow(clippy::cast_possible_truncation)]
        let bar_sec = self.bar_sec_f64() as f32;
        self.controls.evaluate(bar_rel, bar_sec, vocal_a, vocal_b)
    }

    /// The gains and positions the latest frame was mixed with.
    #[cfg(test)]
    pub(super) fn last_target(&self) -> Option<TransitionFrameTarget> {
        self.last_target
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
        let trim_a = self.session.deck_a.trim_gain;
        let trim_b = self.session.deck_b.trim_gain;
        let step_frames = self.session.curve_step_frames.max(1);
        let cfg = self.controls.controls().transition;
        let delay_sec = echo_delay_sec(self.bar_sec_f64(), cfg.echo_division);
        let alpha = self.smooth_alpha;
        let bar_frames = self.session.bar_frames.max(1) as f64;
        let rate = f64::from(self.session.sample_rate) / f64::from(self.out_sr);

        for _ in 0..count {
            let src_pos = self.out_to_src_frame(self.out_cursor);
            #[allow(clippy::cast_possible_truncation)]
            let src_idx = src_pos.round() as isize;
            let rel_from_drop = src_idx - drop_isize;

            let idx_b = anchor_b
                .saturating_add(rel_from_drop)
                .saturating_sub(self.active_shift_b);

            // Only Deck A's platter and loop ever move. Playing normally, this reads the
            // same frames as Deck B does below.
            let normal_a = anchor_a as f64 + src_pos - self.session.drop_frame as f64;
            let source = self.source_at(&self.source_a, src_pos);
            let (mut al, mut ar) = self
                .session
                .deck_a
                .sample_moved(normal_a, source, bar_frames, rate);
            #[allow(clippy::cast_possible_truncation)]
            let read_idx_a = (normal_a + source.offset_bars * bar_frames).round() as isize;
            if self.xfade_a_remaining > 0 {
                let prev = self.source_at(&self.prev_source_a, src_pos);
                let (pl, pr) = self
                    .session
                    .deck_a
                    .sample_moved(normal_a, prev, bar_frames, rate);
                let w_prev = self.xfade_a_remaining as f32 / self.xfade_total as f32;
                al += w_prev * (pl - al);
                ar += w_prev * (pr - ar);
                self.xfade_a_remaining -= 1;
                if self.xfade_a_remaining == 0 {
                    self.follow_source_controls();
                }
            }

            let (raw_al, raw_ar, raw_bl, raw_br) = if same_rate {
                let (mut bl, mut br) = self.session.deck_b.sample_at(idx_b);
                if self.xfade_remaining > 0 {
                    let prev_idx_b = anchor_b
                        .saturating_add(rel_from_drop)
                        .saturating_sub(self.prev_shift_b);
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

            let (va, vb) = if cfg.vocal_ducking {
                (
                    self.session.deck_a.vocal_at(read_idx_a, step_frames),
                    self.session.deck_b.vocal_at(idx_b, step_frames),
                )
            } else {
                (0.0, 0.0)
            };

            let target = self.evaluate_at(src_pos, va, vb);
            #[cfg(test)]
            {
                self.last_target = Some(target);
            }

            // Per-deck chain: raw * trim_gain -> ThreeBandIsolator -> StereoTptSvf.
            let (iso_al, iso_ar) = self.iso_a.process_frame(
                raw_al * trim_a,
                raw_ar * trim_a,
                DeckGains {
                    low: target.deck_a.low,
                    mid: target.deck_a.mid,
                    high: target.deck_a.high,
                    fader: 1.0,
                },
            );
            let (iso_bl, iso_br) = self.iso_b.process_frame(
                raw_bl * trim_b,
                raw_br * trim_b,
                DeckGains {
                    low: target.deck_b.low,
                    mid: target.deck_b.mid,
                    high: target.deck_b.high,
                    fader: 1.0,
                },
            );

            let (filt_al, filt_ar) = self.svf_a.process(
                iso_al,
                iso_ar,
                target.deck_a.filter,
                target.deck_a.filter_res,
            );
            let (filt_bl, filt_br) = self.svf_b.process(
                iso_bl,
                iso_br,
                target.deck_b.filter,
                target.deck_b.filter_res,
            );

            // Smooth dry faders and pre-fader FX sends to avoid clicks on cuts/solos.
            self.cur_fader_a += alpha * (target.deck_a.fader - self.cur_fader_a);
            self.cur_fader_b += alpha * (target.deck_b.fader - self.cur_fader_b);
            self.cur_echo_a += alpha * (target.deck_a.echo_send - self.cur_echo_a);
            self.cur_echo_b += alpha * (target.deck_b.echo_send - self.cur_echo_b);
            self.cur_reverb_a += alpha * (target.deck_a.reverb_send - self.cur_reverb_a);
            self.cur_reverb_b += alpha * (target.deck_b.reverb_send - self.cur_reverb_b);

            let dry_l = filt_al * self.cur_fader_a + filt_bl * self.cur_fader_b;
            let dry_r = filt_ar * self.cur_fader_a + filt_br * self.cur_fader_b;

            let echo_in_l = filt_al * self.cur_echo_a + filt_bl * self.cur_echo_b;
            let echo_in_r = filt_ar * self.cur_echo_a + filt_br * self.cur_echo_b;
            let (echo_l, echo_r) =
                self.echo
                    .process(echo_in_l, echo_in_r, delay_sec, cfg.echo_feedback);

            let rev_in_l = filt_al * self.cur_reverb_a + filt_bl * self.cur_reverb_b;
            let rev_in_r = filt_ar * self.cur_reverb_a + filt_br * self.cur_reverb_b;
            let (rev_l, rev_r) = self.reverb.process(rev_in_l, rev_in_r, cfg.reverb_decay);

            let (lim_l, lim_r) = self
                .limiter
                .process_frame(dry_l + echo_l + rev_l, dry_r + echo_r + rev_r);
            out.push(lim_l);
            out.push(lim_r);

            self.out_cursor += 1;
        }

        count
    }
}

/// How many frames of the session Deck B is shifted later by the bar offset and nudge.
pub(super) fn compute_shift_frames(
    bar_frames: usize,
    sample_rate: u32,
    controls: DoubleLiveControls,
) -> isize {
    let bar = isize::try_from(bar_frames).unwrap_or(0);
    let bar_shift = (controls.bar_offset_b as isize).saturating_mul(bar);
    #[allow(clippy::cast_possible_truncation)]
    let nudge_shift =
        (f64::from(controls.nudge_ms) / 1000.0 * f64::from(sample_rate)).round() as isize;
    bar_shift.saturating_add(nudge_shift)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use overtone_model::{DeckSide, DoubleTransitionConfig, DoubleTransitionPreset};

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
            tempo_ratio_b: 1.0,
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

    #[test]
    fn echo_out_wash_tail_rings_out_after_deck_a_cuts_at_drop_and_seek_clears_it() {
        let sr = 48_000_u32;
        let bar_frames = sr as usize; // 1.0 s per bar
        let drop_frame = 4 * bar_frames; // 4 bars pre-roll
        let total_frames = 7 * bar_frames; // 3 bars post-drop

        // Deck A = steady 1 kHz tone; Deck B = silence (so any post-drop energy must be A's wet tail).
        let tone_a: Vec<f32> = (0..total_frames)
            .flat_map(|n| {
                #[allow(clippy::cast_possible_truncation)]
                let s = (0.4 * (TAU * 1_000.0 * n as f64 / f64::from(sr)).sin()) as f32;
                [s, s]
            })
            .collect();
        let silent_b = vec![0.0_f32; total_frames * 2];

        let mut session = make_session(tone_a, silent_b, drop_frame);
        session.bar_frames = bar_frames;
        session.initial_controls.transition =
            DoubleTransitionConfig::for_preset(DoubleTransitionPreset::EchoOutWash);

        let mut mixer = DoubleMixer::new(session, sr);
        let mut out = Vec::new();
        mixer.render_frames(total_frames, &mut out);

        // 0.05 s .. 0.55 s AFTER Drop 0 (well past the 6 ms fader cut), Deck A's dry fader is 0
        // and Deck B is silent, so the echo + reverb tail must still have strong energy!
        let tail_start = (drop_frame + sr as usize / 20) * 2;
        let tail_end = (drop_frame + (sr as usize * 11) / 20) * 2;
        let tail_rms: f32 = (out[tail_start..tail_end].iter().map(|s| s * s).sum::<f32>()
            / (tail_end - tail_start) as f32)
            .sqrt();
        assert!(
            tail_rms > 0.05,
            "expected audible echo/reverb tail after Drop 0 cut, got RMS {tail_rms}"
        );

        // Seeking directly to Drop 0 + 0.25 s resets echo/reverb so no stale tail bleeds in.
        mixer.seek_output_frame((drop_frame + sr as usize / 4) as u64);
        let mut seek_out = Vec::new();
        mixer.render_frames(sr as usize / 4, &mut seek_out);
        let seek_peak = seek_out.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            seek_peak < 1e-5,
            "seek failed to clear FX tails, got peak {seek_peak}"
        );
    }

    /// A session with 1 s bars, the drop after 4 of them, and Deck B silent.
    fn effect_session(preset: DoubleTransitionPreset, deck_a: Vec<f32>) -> DoubleSession {
        let silent = vec![0.0_f32; deck_a.len()];
        let mut session = make_session(deck_a, silent, 4 * 48_000);
        session.initial_controls.transition = DoubleTransitionConfig::for_preset(preset);
        session
    }

    fn render_all(session: DoubleSession) -> Vec<f32> {
        let frames = session.timeline_frames;
        let mut mixer = DoubleMixer::new(session, 48_000);
        let mut out = Vec::new();
        mixer.render_frames(frames, &mut out);
        out
    }

    /// A stereo signal of `bars` one-second bars, from its value at each frame.
    fn signal(bars: usize, value: impl Fn(usize) -> f64) -> Vec<f32> {
        (0..bars * 48_000)
            .flat_map(|n| {
                #[allow(clippy::cast_possible_truncation)]
                let s = value(n) as f32;
                [s, s]
            })
            .collect()
    }

    /// Left channel of the output between two bar positions relative to the drop.
    fn between(out: &[f32], from_bar: f64, to_bar: f64) -> Vec<f32> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let frame = |bar: f64| ((4.0 + bar) * 48_000.0).round() as usize;
        (frame(from_bar)..frame(to_bar))
            .map(|n| out[n * 2])
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    fn crossings(samples: &[f32]) -> usize {
        samples
            .windows(2)
            .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
            .count()
    }

    fn noise(n: usize) -> f64 {
        let hashed = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
        hashed as f64 / f64::from(1_u32 << 24) * 0.4 - 0.2
    }

    #[test]
    fn a_reversed_platter_reads_the_recording_backwards() {
        let bar_frames = 48_000.0;
        let deck = DoubleDeckAudio {
            samples: Arc::new(signal(1, noise)),
            anchor_frame: 0,
            trim_gain: 1.0,
            vocal_curve: Arc::new(Vec::new()),
        };
        for i in 0..200_u16 {
            // Normal playback would be at 500 + i; at speed -1 the deck is at 500 - i.
            let source = DeckSource {
                offset_bars: -2.0 * f64::from(i) / 48_000.0,
                speed: -1.0,
                ..DeckSource::NORMAL
            };
            let (left, _) = deck.sample_moved(500.0 + f64::from(i), source, bar_frames, 1.0);
            let expected = deck.samples[(500 - usize::from(i)) * 2];
            assert!((left - expected).abs() < 2e-3, "{i}: {left} != {expected}");
        }
    }

    #[test]
    fn backspin_plays_earlier_audio_in_reverse() {
        // A tone that only gets louder: heard backwards, it gets quieter.
        let rising = |n: usize| {
            0.5 * n as f64 / (6.0 * 48_000.0) * (TAU * 500.0 * n as f64 / 48_000.0).sin()
        };
        let session = effect_session(DoubleTransitionPreset::Backspin, signal(6, rising));
        let out = render_all(session);
        // The 2-beat window: the throw ends at -0.425 bars.
        let early = between(&out, -0.40, -0.30);
        let late = between(&out, -0.22, -0.12);
        assert!(
            rms(&early) > rms(&late) * 1.03,
            "{} {}",
            rms(&early),
            rms(&late)
        );
        // Several times the recorded 50 crossings per 0.1 s.
        assert!(crossings(&early) > 120, "{}", crossings(&early));
        assert!(crossings(&late) < crossings(&early));
    }

    #[test]
    fn brake_lowers_the_pitch_to_silence_before_the_drop() {
        let tone = |n: usize| 0.4 * (TAU * 1_000.0 * n as f64 / 48_000.0).sin();
        let session = effect_session(DoubleTransitionPreset::Brake, signal(6, tone));
        let out = render_all(session);
        let counts: Vec<usize> = [(-1.2, -1.1), (-0.75, -0.65), (-0.35, -0.25)]
            .iter()
            .map(|&(from, to)| crossings(&between(&out, from, to)))
            .collect();
        assert!((99..=101).contains(&counts[0]), "{counts:?}");
        assert!((55..=75).contains(&counts[1]), "{counts:?}");
        assert!((20..=40).contains(&counts[2]), "{counts:?}");
        let stopped = rms(&between(&out, -0.005, 0.0));
        assert!(stopped < 0.03, "{stopped}");
    }

    #[test]
    fn loop_roll_repeats_the_beat_it_engaged_on() {
        let session = effect_session(DoubleTransitionPreset::LoopRoll, signal(6, noise));
        let out = render_all(session);
        // Past the splice and the filters' memory, each pass matches the one it repeats.
        for (first, again, length) in [
            (-1.0, -0.75, 0.25),
            (-0.5, -0.375, 0.125),
            (-0.25, -0.1875, 0.0625),
            (-0.125, -0.09375, 0.031_25),
        ] {
            let skip = 0.01;
            let a = between(&out, first + skip, first + length);
            let b = between(&out, again + skip, again + length);
            let worst = a
                .iter()
                .zip(&b)
                .map(|(x, y)| (x - y).abs())
                .fold(0.0_f32, f32::max);
            assert!(rms(&a) > 0.05, "silent at {first}");
            assert!(worst < 2e-3, "pass at {again} differs by {worst}");
        }
    }

    #[test]
    fn a_platter_or_loop_preset_leaves_the_audio_before_its_window_alone() {
        let solo = {
            let mut session = effect_session(DoubleTransitionPreset::Brake, signal(6, noise));
            session.initial_controls.solo = Some(DeckSide::A);
            render_all(session)
        };
        for preset in [
            DoubleTransitionPreset::Backspin,
            DoubleTransitionPreset::Brake,
            DoubleTransitionPreset::LoopRoll,
        ] {
            let out = render_all(effect_session(preset, signal(6, noise)));
            let before = 2 * 48_000 * 2;
            assert_eq!(out[..before], solo[..before], "{preset:?}");
        }
    }

    #[test]
    fn effect_tails_ring_past_the_drop_and_match_after_a_seek() {
        for (preset, window_start) in [
            (DoubleTransitionPreset::EchoOut, 3 * 48_000),
            (DoubleTransitionPreset::ReverbOut, 0),
        ] {
            // Four bars of pre-roll are the whole reverb window, so add four more ahead of it.
            let mut session = effect_session(preset, signal(11, noise));
            session.drop_frame += 4 * 48_000;
            session.deck_a.anchor_frame = session.drop_frame;
            session.deck_b.anchor_frame = session.drop_frame;
            let drop = session.drop_frame;
            let seek_to = window_start + 4 * 48_000 - 24_000;
            let frames = session.timeline_frames;

            let mut mixer = DoubleMixer::new(session, 48_000);
            let mut played = Vec::new();
            mixer.render_frames(frames, &mut played);
            mixer.seek_output_frame(seek_to as u64);
            let mut sought = Vec::new();
            mixer.render_frames(frames, &mut sought);

            let tail = &played[(drop + 2_400) * 2..(drop + 48_000) * 2];
            assert!(rms(tail) > 0.01, "{preset:?} tail rms {}", rms(tail));
            let worst = played[drop * 2..]
                .iter()
                .zip(&sought[(drop - seek_to) * 2..])
                .map(|(x, y)| (x - y).abs())
                .fold(0.0_f32, f32::max);
            assert!(worst < 2e-3, "{preset:?} differs by {worst}");
        }
    }

    /// The largest step between neighboring output frames from `from`.
    fn worst_step(out: &[f32], from: usize) -> f32 {
        out[from * 2..]
            .as_chunks::<2>()
            .0
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs())
            .fold(0.0_f32, f32::max)
    }

    /// Each preset's moves that can be left out, with their controls.
    fn skippable() -> Vec<(DoubleLiveControls, overtone_model::DeckMove)> {
        DoubleTransitionPreset::ALL
            .into_iter()
            .flat_map(|preset| {
                let controls = DoubleLiveControls {
                    transition: DoubleTransitionConfig::for_preset(preset),
                    ..DoubleLiveControls::default()
                };
                crate::double::deck_moves(controls, 16, 32)
                    .into_iter()
                    .filter(|m| !m.held.is_empty())
                    .map(move |m| (controls, m))
            })
            .collect()
    }

    #[test]
    fn leaving_a_move_out_or_putting_it_back_never_clicks() {
        const HZ: f64 = 110.0;
        /// Bars of audio before the drop, and after it, at 1 s a bar.
        const BEFORE: usize = 16;
        const AFTER: usize = 9;
        let tone = |n: usize| 0.4 * (TAU * HZ * n as f64 / 48_000.0).sin();
        let audio = signal(BEFORE + AFTER, tone);
        let mut session = make_session(audio.clone(), audio, BEFORE * 48_000);
        session.deck_b.anchor_frame = session.drop_frame;
        let cases = skippable();
        let kinds: std::collections::HashSet<_> = cases.iter().map(|(_, m)| m.kind).collect();
        assert!(kinds.len() >= 11, "{kinds:?}");
        let mut worst = 0.0_f32;
        for (controls, m) in cases {
            let skipped = DoubleLiveControls {
                without: Some(overtone_model::SkippedMove::of(&m)),
                ..controls
            };
            session.initial_controls = controls;
            // In the middle of the move, and just after it starts and ends.
            let middle = f32::midpoint(m.start_bar, m.end_bar);
            for (rate, at) in [
                (48_000_u32, middle + 0.004),
                (44_100, middle + 0.01),
                (48_000, m.start_bar + 0.015),
                (44_100, m.end_bar + 0.02),
            ] {
                let mut mixer = DoubleMixer::new(session.clone(), rate);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let frames = |sec: f64| (sec * f64::from(rate)).round() as usize;
                let start = (BEFORE as f64 + f64::from(at) - 0.2).max(0.0);
                mixer.seek_output_frame(frames(start) as u64);
                let mut out = Vec::new();
                mixer.render_frames(frames(0.2), &mut out);
                let from = out.len() / 2 - 100;
                mixer.set_controls(skipped);
                assert_eq!(mixer.controls().without, skipped.without, "{m:?}");
                mixer.render_frames(frames(0.05), &mut out);
                mixer.set_controls(controls);
                mixer.render_frames(frames(0.05), &mut out);
                // A burst that outruns the crossfade.
                for burst in [skipped, controls, skipped, controls] {
                    mixer.set_controls(burst);
                    mixer.render_frames(frames(0.002), &mut out);
                }
                mixer.render_frames(frames(0.05), &mut out);
                let step = worst_step(&out, from);
                // Two decks of the tone at up to 4x speed, plus a crossfade.
                #[allow(clippy::cast_possible_truncation)]
                let limit = (0.8 * TAU * HZ * 4.0 / f64::from(rate)
                    + 0.8 / (0.008 * f64::from(rate))) as f32;
                assert!(
                    step < limit,
                    "{m:?} at {rate}, bar {at}: {step} over {limit}"
                );
                // Apart from a platter, no louder a jump than the tone's own.
                if !matches!(
                    m.kind,
                    overtone_model::DeckMoveKind::Backspin
                        | overtone_model::DeckMoveKind::Brake
                        | overtone_model::DeckMoveKind::LoopRoll
                ) {
                    worst = worst.max(step * rate as f32 / 48_000.0);
                }
            }
        }
        // Two 0.4 tones in step, moving 0.012 a sample at most.
        assert!(worst < 0.03, "{worst}");
    }

    #[test]
    fn two_full_basslines_never_pass_full_scale() {
        let tone = |n: usize| (TAU * 55.0 * n as f64 / 48_000.0).sin();
        let audio = signal(20, tone);
        let mut session = make_session(audio.clone(), audio, 16 * 48_000);
        session.initial_controls.transition =
            DoubleTransitionConfig::for_preset(DoubleTransitionPreset::EqBlend);
        session.deck_a.trim_gain = 1.4;
        session.deck_b.trim_gain = 1.4;
        let swap = crate::double::deck_moves(session.initial_controls, 16, 4)
            .into_iter()
            .find(|m| m.kind == overtone_model::DeckMoveKind::BassSwap)
            .expect("a swap");
        session.initial_controls.without = Some(overtone_model::SkippedMove::of(&swap));
        let out = render_all(session);
        let peak = out.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(peak <= 1.0, "{peak}");
        // Both were there: louder than either alone would be.
        assert!(peak > 0.9, "{peak}");
    }

    #[test]
    fn changing_controls_mid_move_never_clicks() {
        const HZ: f64 = 110.0;
        let tone = |n: usize| 0.4 * (TAU * HZ * n as f64 / 48_000.0).sin();
        let audio = signal(6, tone);
        for preset in [
            DoubleTransitionPreset::Backspin,
            DoubleTransitionPreset::Brake,
            DoubleTransitionPreset::LoopRoll,
        ] {
            let moving = DoubleLiveControls {
                transition: DoubleTransitionConfig::for_preset(preset),
                ..DoubleLiveControls::default()
            };
            let solo = DoubleLiveControls {
                solo: Some(DeckSide::A),
                ..moving
            };
            let other = DoubleLiveControls {
                transition: DoubleTransitionConfig::for_preset(DoubleTransitionPreset::DoubleDrop),
                ..moving
            };
            let longer = DoubleLiveControls {
                transition: DoubleTransitionConfig {
                    duration_bars: 2.0,
                    ..moving.transition
                },
                ..moving
            };
            for (rate, at_bar) in [(48_000_u32, -0.3), (44_100, -0.22), (48_000, -0.17)] {
                // One change, one undone at once, and a burst that outruns the crossfade.
                for (changes, gap_sec) in [
                    (vec![solo, moving], 0.05),
                    (vec![other, moving], 0.05),
                    (vec![longer, moving], 0.05),
                    (vec![solo, moving, other, longer, solo, moving], 0.002),
                ] {
                    let mut session = effect_session(preset, audio.clone());
                    session.initial_controls = moving;
                    let mut mixer = DoubleMixer::new(session, rate);
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let frames = |sec: f64| (sec * f64::from(rate)).round() as usize;
                    let mut out = Vec::new();
                    mixer.render_frames(frames(4.0 + at_bar), &mut out);
                    let from = out.len() / 2 - 100;
                    for controls in changes {
                        mixer.set_controls(controls);
                        mixer.render_frames(frames(gap_sec), &mut out);
                    }
                    let worst = out[from * 2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|frame| frame[0])
                        .collect::<Vec<_>>()
                        .windows(2)
                        .map(|w| (w[1] - w[0]).abs())
                        .fold(0.0_f32, f32::max);
                    // The tone at up to 4x speed, plus a crossfade between two of it.
                    #[allow(clippy::cast_possible_truncation)]
                    let limit = (0.4 * TAU * HZ * 4.0 / f64::from(rate)
                        + 0.8 / (0.008 * f64::from(rate))) as f32;
                    assert!(
                        worst < limit,
                        "{preset:?} at {rate}, bar {at_bar}: step {worst} over {limit}"
                    );
                }
            }
        }
    }
}
