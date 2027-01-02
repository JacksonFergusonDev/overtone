//! Real-time stereo DJ FX primitives for Quick Double transitions:
//!
//! - [`StereoTptSvf`]: Cytomic Linear Trapezoidal Integrated state-variable filter
//!   with bipolar LPF/HPF sweep, bit-transparent bypass, resonance gain compensation,
//!   and ~10 ms parameter smoothing.
//! - [`BeatSyncedEcho`]: stereo ping-pong dub echo with pre-allocated 4.5 s ring
//!   buffers, 250 Hz HPF / 5.5 kHz LPF feedback damping, and soft `tanh` saturation.
//! - [`DattorroPlate`]: Jon Dattorro (1997) stereo plate reverb with 180 Hz input
//!   HPF, 4 input all-pass diffusers, figure-8 damped tank, and stereo output taps.
//!
//! Every processor is 100% safe Rust and allocation-free per audio frame.

use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

use overtone_model::EchoDivision;

/// Below this absolute bipolar knob value, [`StereoTptSvf`] is bit-transparently bypassed.
pub const SVF_BYPASS_THRESHOLD: f32 = 0.005;
/// Above this absolute bipolar knob value, [`StereoTptSvf`] is 100% wet (smooth blend in between).
pub const SVF_FULL_WET_THRESHOLD: f32 = 0.04;

/// Maximum pre-allocated stereo echo buffer duration in seconds (covers 1-bar echo down to ~55 BPM).
pub const MAX_ECHO_BUFFER_SEC: f64 = 4.5;
/// Minimum clamped echo delay time in seconds.
pub const MIN_ECHO_DELAY_SEC: f64 = 0.02;
/// Maximum clamped echo delay time in seconds.
pub const MAX_ECHO_DELAY_SEC: f64 = 4.4;

/// Computes the beat-synced delay time in seconds for a bar duration and [`EchoDivision`].
#[inline]
pub fn echo_delay_sec(bar_sec: f64, division: EchoDivision) -> f64 {
    (bar_sec * division.bar_fraction()).clamp(MIN_ECHO_DELAY_SEC, MAX_ECHO_DELAY_SEC)
}

/// Cytomic Linear Trapezoidal Integrated stereo state-variable filter (`f64` state).
///
/// Bipolar knob `p in [-1.0, 1.0]`:
/// - `|p| < 0.005`: bit-transparent bypass
/// - `0.005 <= |p| <= 0.04`: smooth wet/dry blend
/// - `p < 0`: low-pass sweep from `20,000 Hz` down to `80 Hz`
/// - `p > 0`: high-pass sweep from `20 Hz` up to `12,000 Hz`
#[derive(Debug, Clone)]
pub struct StereoTptSvf {
    sample_rate: f64,
    smooth_alpha: f64,
    cur_knob: f64,
    cur_cutoff_hz: f64,
    cur_k: f64,
    was_bypassed: bool,
    last_highpass: bool,
    ic1eq_l: f64,
    ic2eq_l: f64,
    ic1eq_r: f64,
    ic2eq_r: f64,
}

impl StereoTptSvf {
    const MIN_Q: f64 = FRAC_1_SQRT_2;
    const MAX_Q: f64 = 4.5;
    /// Absolute knob threshold where full resonance Q is reached (ramps smoothly from bypass).
    const RES_RAMP_END: f64 = 0.15;

    /// The cutoff in Hz and damping `k` that the knob at `p` settles on.
    fn tuning(p: f64, resonance: f32, sample_rate: f64) -> (f64, f64) {
        let t = p.abs();
        let cutoff = if p > 0.0 {
            20.0 * (12_000.0_f64 / 20.0).powf(t)
        } else {
            20_000.0 * (80.0_f64 / 20_000.0).powf(t)
        };
        let raw_res = if resonance.is_finite() {
            f64::from(resonance.clamp(0.0, 1.0))
        } else {
            0.0
        };
        // Ramp effective resonance smoothly from 0 at bypass so entering/exiting bypass never jumps in level.
        let bypass = f64::from(SVF_BYPASS_THRESHOLD);
        let res_scale = ((t - bypass) / (Self::RES_RAMP_END - bypass)).clamp(0.0, 1.0);
        let q = Self::MIN_Q + (raw_res * res_scale) * (Self::MAX_Q - Self::MIN_Q);
        (cutoff.min(sample_rate * 0.45), 1.0 / q)
    }

    /// The filtered signal's gain and its share of the output, for damping `k`
    /// with the knob `abs_p` from noon.
    fn blend(k: f64, abs_p: f64) -> (f64, f64) {
        // Gentle resonance gain compensation keeps resonant peaks controlled without gutting passband level.
        let q = (1.0 / k).max(Self::MIN_Q);
        let comp = 1.0 / (q / Self::MIN_Q).powf(0.25);
        let bypass = f64::from(SVF_BYPASS_THRESHOLD);
        let full_wet = f64::from(SVF_FULL_WET_THRESHOLD);
        let wet = ((abs_p - bypass) / (full_wet - bypass)).min(1.0);
        (comp, wet)
    }

    /// How much of a steady tone at `hz` gets through once the knob has
    /// settled.
    pub(super) fn gain(hz: f64, knob: f32, resonance: f32, sample_rate: f64) -> f64 {
        let p = f64::from(knob.clamp(-1.0, 1.0));
        if p.abs() < f64::from(SVF_BYPASS_THRESHOLD) {
            return 1.0;
        }
        let (cutoff, k) = Self::tuning(p, resonance, sample_rate);
        let w = (PI * hz / sample_rate).tan() / (PI * cutoff / sample_rate).tan();
        // The prototype 1 / (s^2 + ks + 1) at s = jw, times s^2 for a high-pass.
        let (re, im) = (1.0 - w * w, k * w);
        let top = if p > 0.0 { -w * w } else { 1.0 };
        let norm = top / (re * re + im * im);
        let (comp, wet) = Self::blend(k, p.abs());
        let filtered = comp * wet * norm;
        ((1.0 - wet) + filtered * re).hypot(filtered * im)
    }

    pub fn new(sample_rate: u32) -> Self {
        let mut svf = Self {
            sample_rate: 48_000.0,
            smooth_alpha: 0.0,
            cur_knob: 0.0,
            cur_cutoff_hz: 1_000.0,
            cur_k: 1.0 / Self::MIN_Q,
            was_bypassed: true,
            last_highpass: false,
            ic1eq_l: 0.0,
            ic2eq_l: 0.0,
            ic1eq_r: 0.0,
            ic2eq_r: 0.0,
        };
        svf.set_sample_rate(sample_rate);
        svf
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = f64::from(sample_rate.max(8_000));
        self.sample_rate = sr;
        // ~10 ms 1-pole parameter smoothing on knob, cutoff, and damping.
        self.smooth_alpha = 1.0 - (-1.0 / (0.010 * sr)).exp();
        self.reset();
    }

    pub fn reset(&mut self) {
        self.cur_knob = 0.0;
        self.ic1eq_l = 0.0;
        self.ic2eq_l = 0.0;
        self.ic1eq_r = 0.0;
        self.ic2eq_r = 0.0;
        self.was_bypassed = true;
    }

    /// Processes one stereo frame with bipolar filter `knob in [-1.0, 1.0]` and
    /// `resonance in [0.0, 1.0]`.
    #[inline]
    pub fn process(&mut self, in_l: f32, in_r: f32, knob: f32, resonance: f32) -> (f32, f32) {
        let safe_l = if in_l.is_finite() { in_l } else { 0.0 };
        let safe_r = if in_r.is_finite() { in_r } else { 0.0 };
        let target_p = if knob.is_finite() {
            f64::from(knob.clamp(-1.0, 1.0))
        } else {
            0.0
        };
        let bypass = f64::from(SVF_BYPASS_THRESHOLD);
        if self.was_bypassed && target_p.abs() < bypass {
            return (safe_l, safe_r);
        }

        // Smooth the bipolar knob first so returning to 0.0 or flipping LPF<->HPF
        // glides through the wet/dry crossfade without a hard state-reset click.
        self.cur_knob += self.smooth_alpha * (target_p - self.cur_knob);
        let p = self.cur_knob;
        let abs_p = p.abs();
        if abs_p < bypass {
            if !self.was_bypassed {
                self.ic1eq_l = 0.0;
                self.ic2eq_l = 0.0;
                self.ic1eq_r = 0.0;
                self.ic2eq_r = 0.0;
                self.was_bypassed = true;
            }
            if target_p.abs() < bypass {
                self.cur_knob = 0.0;
            }
            return (safe_l, safe_r);
        }

        let is_highpass = p > 0.0;
        let (target_cutoff, target_k) = Self::tuning(p, resonance, self.sample_rate);

        if self.was_bypassed || self.last_highpass != is_highpass {
            self.cur_cutoff_hz = target_cutoff;
            self.cur_k = target_k;
            self.ic1eq_l = 0.0;
            self.ic2eq_l = 0.0;
            self.ic1eq_r = 0.0;
            self.ic2eq_r = 0.0;
            self.was_bypassed = false;
            self.last_highpass = is_highpass;
        } else {
            self.cur_cutoff_hz += self.smooth_alpha * (target_cutoff - self.cur_cutoff_hz);
            self.cur_k += self.smooth_alpha * (target_k - self.cur_k);
        }

        let g = (PI * (self.cur_cutoff_hz / self.sample_rate).clamp(1e-4, 0.45)).tan();
        let k = self.cur_k;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;

        let v0_l = f64::from(safe_l);
        let v3_l = v0_l - self.ic2eq_l;
        let v1_l = a1 * self.ic1eq_l + a2 * v3_l;
        let v2_l = self.ic2eq_l + a2 * self.ic1eq_l + a3 * v3_l;
        self.ic1eq_l = 2.0 * v1_l - self.ic1eq_l;
        self.ic2eq_l = 2.0 * v2_l - self.ic2eq_l;

        let v0_r = f64::from(safe_r);
        let v3_r = v0_r - self.ic2eq_r;
        let v1_r = a1 * self.ic1eq_r + a2 * v3_r;
        let v2_r = self.ic2eq_r + a2 * self.ic1eq_r + a3 * v3_r;
        self.ic1eq_r = 2.0 * v1_r - self.ic1eq_r;
        self.ic2eq_r = 2.0 * v2_r - self.ic2eq_r;

        let (filt_l, filt_r) = if is_highpass {
            (v0_l - k * v1_l - v2_l, v0_r - k * v1_r - v2_r)
        } else {
            (v2_l, v2_r)
        };

        let (comp, wet) = Self::blend(k, abs_p);
        let dry = 1.0 - wet;

        #[allow(clippy::cast_possible_truncation)]
        let out_l = (v0_l * dry + filt_l * comp * wet) as f32;
        #[allow(clippy::cast_possible_truncation)]
        let out_r = (v0_r * dry + filt_r * comp * wet) as f32;
        (out_l, out_r)
    }
}

/// Beat-synced stereo ping-pong dub echo with pre-allocated 4.5 s ring buffers.
///
/// Feedback path applies a `250 Hz` 1-pole HPF, a `5,500 Hz` 1-pole LPF, soft `tanh`
/// saturation, and L<->R cross-feedback for wide stereo ping-pong repeats.
#[derive(Debug, Clone)]
pub struct BeatSyncedEcho {
    sample_rate: f64,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_idx: usize,
    hp_alpha: f64,
    lp_alpha: f64,
    hp_state_l: f64,
    hp_state_r: f64,
    lp_state_l: f64,
    lp_state_r: f64,
    delay_smooth_alpha: f64,
    cur_delay_samples: f64,
}

impl BeatSyncedEcho {
    pub fn new(sample_rate: u32) -> Self {
        let mut echo = Self {
            sample_rate: 48_000.0,
            buf_l: Vec::new(),
            buf_r: Vec::new(),
            write_idx: 0,
            hp_alpha: 0.0,
            lp_alpha: 0.0,
            hp_state_l: 0.0,
            hp_state_r: 0.0,
            lp_state_l: 0.0,
            lp_state_r: 0.0,
            delay_smooth_alpha: 0.0,
            cur_delay_samples: 0.0,
        };
        echo.set_sample_rate(sample_rate);
        echo
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = f64::from(sample_rate.max(8_000));
        self.sample_rate = sr;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let len = ((MAX_ECHO_BUFFER_SEC * sr).ceil() as usize).max(64) + 4;
        self.buf_l.resize(len, 0.0);
        self.buf_r.resize(len, 0.0);
        self.hp_alpha = 1.0 - (-TAU * 250.0 / sr).exp();
        self.lp_alpha = 1.0 - (-TAU * 5_500.0 / sr).exp();
        self.delay_smooth_alpha = 1.0 - (-1.0 / (0.015 * sr)).exp();
        self.reset();
    }

    pub fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_idx = 0;
        self.hp_state_l = 0.0;
        self.hp_state_r = 0.0;
        self.lp_state_l = 0.0;
        self.lp_state_r = 0.0;
        self.cur_delay_samples = 0.0;
    }

    /// Processes one stereo send frame and returns the wet echo return `(L, R)`.
    #[inline]
    pub fn process(&mut self, in_l: f32, in_r: f32, delay_sec: f64, feedback: f32) -> (f32, f32) {
        let len = self.buf_l.len();
        if len < 4 {
            return (0.0, 0.0);
        }

        let safe_l = if in_l.is_finite() { in_l } else { 0.0 };
        let safe_r = if in_r.is_finite() { in_r } else { 0.0 };
        let clamped_sec = if delay_sec.is_finite() {
            delay_sec.clamp(MIN_ECHO_DELAY_SEC, MAX_ECHO_DELAY_SEC)
        } else {
            0.5
        };
        let max_delay = (len - 2) as f64;
        let target_delay = (clamped_sec * self.sample_rate).clamp(1.0, max_delay);
        if self.cur_delay_samples <= 0.0 {
            self.cur_delay_samples = target_delay;
        } else {
            self.cur_delay_samples +=
                self.delay_smooth_alpha * (target_delay - self.cur_delay_samples);
        }

        let (tap_l, tap_r) = self.read_fractional(self.cur_delay_samples);

        // Feedback loop damping: 250 Hz 1-pole HPF -> 5.5 kHz 1-pole LPF.
        let tl = f64::from(tap_l);
        self.hp_state_l += self.hp_alpha * (tl - self.hp_state_l);
        let hp_l = tl - self.hp_state_l;
        self.lp_state_l += self.lp_alpha * (hp_l - self.lp_state_l);
        let damped_l = self.lp_state_l;

        let tr = f64::from(tap_r);
        self.hp_state_r += self.hp_alpha * (tr - self.hp_state_r);
        let hp_r = tr - self.hp_state_r;
        self.lp_state_r += self.lp_alpha * (hp_r - self.lp_state_r);
        let damped_r = self.lp_state_r;

        let fb = if feedback.is_finite() {
            f64::from(feedback.clamp(0.0, 0.85))
        } else {
            0.0
        };

        // Asymmetric stereo injection + L<->R cross-feedback creates distinct ping-pong bounce
        // even for mono/centered inputs while preserving stereo width.
        let inject_l = 0.75 * f64::from(safe_l) + 0.25 * f64::from(safe_r);
        let inject_r = 0.25 * f64::from(safe_r);

        #[allow(clippy::cast_possible_truncation)]
        let write_l = (inject_l + damped_r * fb).tanh() as f32;
        #[allow(clippy::cast_possible_truncation)]
        let write_r = (inject_r + damped_l * fb).tanh() as f32;

        self.buf_l[self.write_idx] = write_l;
        self.buf_r[self.write_idx] = write_r;
        self.write_idx += 1;
        if self.write_idx >= len {
            self.write_idx = 0;
        }

        (tap_l, tap_r)
    }

    #[inline]
    fn read_fractional(&self, delay_samples: f64) -> (f32, f32) {
        let len = self.buf_l.len();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let whole = delay_samples.floor() as usize;
        #[allow(clippy::cast_possible_truncation)]
        let frac = (delay_samples - delay_samples.floor()) as f32;

        let idx0 = (self.write_idx + len - (whole % len)) % len;
        let idx1 = if idx0 == 0 { len - 1 } else { idx0 - 1 };

        let l = self.buf_l[idx0] + frac * (self.buf_l[idx1] - self.buf_l[idx0]);
        let r = self.buf_r[idx0] + frac * (self.buf_r[idx1] - self.buf_r[idx0]);
        (l, r)
    }
}

/// Simple pre-allocated circular delay line for [`DattorroPlate`].
#[derive(Debug, Clone)]
struct DelayLine {
    buf: Vec<f32>,
    idx: usize,
}

impl DelayLine {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }

    #[inline]
    fn read_end(&self) -> f32 {
        self.buf[self.idx]
    }

    #[inline]
    fn push(&mut self, sample: f32) {
        self.buf[self.idx] = sample;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
    }

    /// Reads `offset` samples behind the current write position.
    #[inline]
    fn tap(&self, offset: usize) -> f32 {
        let len = self.buf.len();
        let back = offset.min(len - 1);
        let pos = (self.idx + len - 1 - back) % len;
        self.buf[pos]
    }
}

/// First-order Schroeder/Dattorro all-pass diffuser backed by a [`DelayLine`].
#[derive(Debug, Clone)]
struct AllPassDiffuser {
    delay: DelayLine,
    coeff: f32,
}

impl AllPassDiffuser {
    fn new(len: usize, coeff: f32) -> Self {
        Self {
            delay: DelayLine::new(len),
            coeff,
        }
    }

    fn reset(&mut self) {
        self.delay.reset();
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let delayed = self.delay.read_end();
        let v = input - self.coeff * delayed;
        self.delay.push(v);
        delayed + self.coeff * v
    }

    #[inline]
    fn tap(&self, offset: usize) -> f32 {
        self.delay.tap(offset)
    }
}

/// Jon Dattorro (1997) stereo plate reverberator with 180 Hz input HPF, 4 input
/// all-pass diffusers, figure-8 damped feedback tank, and stereo output taps.
#[derive(Debug, Clone)]
pub struct DattorroPlate {
    hp_alpha: f32,
    bw_alpha: f32,
    damp_alpha: f32,
    hp_state: f32,
    bw_state: f32,
    damp_a: f32,
    damp_b: f32,
    in_diff_1: AllPassDiffuser,
    in_diff_2: AllPassDiffuser,
    in_diff_3: AllPassDiffuser,
    in_diff_4: AllPassDiffuser,
    tank_a_diff_1: AllPassDiffuser,
    tank_a_delay_1: DelayLine,
    tank_a_diff_2: AllPassDiffuser,
    tank_a_delay_2: DelayLine,
    tank_b_diff_1: AllPassDiffuser,
    tank_b_delay_1: DelayLine,
    tank_b_diff_2: AllPassDiffuser,
    tank_b_delay_2: DelayLine,
    tank_a_out: f32,
    tank_b_out: f32,
    taps_l: [usize; 7],
    taps_r: [usize; 7],
}

impl DattorroPlate {
    /// Original Dattorro paper reference sample rate (Hz).
    const REF_SR: f64 = 29_761.0;

    pub fn new(sample_rate: u32) -> Self {
        let mut plate = Self {
            hp_alpha: 0.0,
            bw_alpha: 0.0,
            damp_alpha: 0.0,
            hp_state: 0.0,
            bw_state: 0.0,
            damp_a: 0.0,
            damp_b: 0.0,
            in_diff_1: AllPassDiffuser::new(1, 0.75),
            in_diff_2: AllPassDiffuser::new(1, 0.75),
            in_diff_3: AllPassDiffuser::new(1, 0.625),
            in_diff_4: AllPassDiffuser::new(1, 0.625),
            tank_a_diff_1: AllPassDiffuser::new(1, -0.70),
            tank_a_delay_1: DelayLine::new(1),
            tank_a_diff_2: AllPassDiffuser::new(1, 0.50),
            tank_a_delay_2: DelayLine::new(1),
            tank_b_diff_1: AllPassDiffuser::new(1, -0.70),
            tank_b_delay_1: DelayLine::new(1),
            tank_b_diff_2: AllPassDiffuser::new(1, 0.50),
            tank_b_delay_2: DelayLine::new(1),
            tank_a_out: 0.0,
            tank_b_out: 0.0,
            taps_l: [0; 7],
            taps_r: [0; 7],
        };
        plate.set_sample_rate(sample_rate);
        plate
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = f64::from(sample_rate.max(8_000));
        let scale = sr / Self::REF_SR;
        let sc = |ref_len: usize| -> usize {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            ((ref_len as f64 * scale).round() as usize).max(1)
        };

        #[allow(clippy::cast_possible_truncation)]
        {
            self.hp_alpha = (1.0 - (-TAU * 180.0 / sr).exp()) as f32;
            self.bw_alpha = (1.0 - (-TAU * 7_500.0 / sr).exp()) as f32;
            self.damp_alpha = (1.0 - (-TAU * 4_800.0 / sr).exp()) as f32;
        }

        // Input diffusers (Dattorro 1997 Table 1).
        self.in_diff_1 = AllPassDiffuser::new(sc(142), 0.75);
        self.in_diff_2 = AllPassDiffuser::new(sc(107), 0.75);
        self.in_diff_3 = AllPassDiffuser::new(sc(379), 0.625);
        self.in_diff_4 = AllPassDiffuser::new(sc(277), 0.625);

        // Figure-8 tank halves.
        self.tank_a_diff_1 = AllPassDiffuser::new(sc(672), -0.70);
        self.tank_a_delay_1 = DelayLine::new(sc(4453));
        self.tank_a_diff_2 = AllPassDiffuser::new(sc(1800), 0.50);
        self.tank_a_delay_2 = DelayLine::new(sc(3720));

        self.tank_b_diff_1 = AllPassDiffuser::new(sc(908), -0.70);
        self.tank_b_delay_1 = DelayLine::new(sc(4217));
        self.tank_b_diff_2 = AllPassDiffuser::new(sc(2656), 0.50);
        self.tank_b_delay_2 = DelayLine::new(sc(3163));

        // Stereo output tap offsets (Dattorro 1997 Table 2).
        self.taps_l = [
            sc(266),
            sc(2974),
            sc(1913),
            sc(1996),
            sc(1990),
            sc(187),
            sc(1066),
        ];
        self.taps_r = [
            sc(353),
            sc(3627),
            sc(1228),
            sc(2673),
            sc(2111),
            sc(335),
            sc(121),
        ];

        self.reset();
    }

    pub fn reset(&mut self) {
        self.hp_state = 0.0;
        self.bw_state = 0.0;
        self.damp_a = 0.0;
        self.damp_b = 0.0;
        self.in_diff_1.reset();
        self.in_diff_2.reset();
        self.in_diff_3.reset();
        self.in_diff_4.reset();
        self.tank_a_diff_1.reset();
        self.tank_a_delay_1.reset();
        self.tank_a_diff_2.reset();
        self.tank_a_delay_2.reset();
        self.tank_b_diff_1.reset();
        self.tank_b_delay_1.reset();
        self.tank_b_diff_2.reset();
        self.tank_b_delay_2.reset();
        self.tank_a_out = 0.0;
        self.tank_b_out = 0.0;
    }

    /// Processes one stereo send frame with `decay in [0.2, 0.92]` and returns the wet stereo plate tail.
    #[inline]
    pub fn process(&mut self, in_l: f32, in_r: f32, decay: f32) -> (f32, f32) {
        let safe_l = if in_l.is_finite() { in_l } else { 0.0 };
        let safe_r = if in_r.is_finite() { in_r } else { 0.0 };
        let decay = if decay.is_finite() {
            decay.clamp(0.2, 0.92)
        } else {
            0.5
        };

        // Mono sum -> 180 Hz input HPF -> bandwidth LPF -> 4 cascaded input diffusers.
        let mono = f32::midpoint(safe_l, safe_r);
        self.hp_state += self.hp_alpha * (mono - self.hp_state);
        let hp = mono - self.hp_state;
        self.bw_state += self.bw_alpha * (hp - self.bw_state);

        let d1 = self.in_diff_1.process(self.bw_state);
        let d2 = self.in_diff_2.process(d1);
        let d3 = self.in_diff_3.process(d2);
        let diffused = self.in_diff_4.process(d3);

        // Tank half A (fed by diffused input + cross-coupled tank B output).
        let a_in = diffused + self.tank_b_out;
        let a_d1 = self.tank_a_diff_1.process(a_in);
        let a_del1 = self.tank_a_delay_1.read_end();
        self.tank_a_delay_1.push(a_d1);
        self.damp_a += self.damp_alpha * (a_del1 - self.damp_a);
        let a_d2 = self.tank_a_diff_2.process(self.damp_a * decay);
        let a_del2 = self.tank_a_delay_2.read_end();
        self.tank_a_delay_2.push(a_d2);

        // Tank half B (fed by diffused input + cross-coupled tank A output).
        let b_in = diffused + self.tank_a_out;
        let b_d1 = self.tank_b_diff_1.process(b_in);
        let b_del1 = self.tank_b_delay_1.read_end();
        self.tank_b_delay_1.push(b_d1);
        self.damp_b += self.damp_alpha * (b_del1 - self.damp_b);
        let b_d2 = self.tank_b_diff_2.process(self.damp_b * decay);
        let b_del2 = self.tank_b_delay_2.read_end();
        self.tank_b_delay_2.push(b_d2);

        self.tank_a_out = a_del2;
        self.tank_b_out = b_del2;

        let out_l = 0.35
            * (self.tank_b_delay_1.tap(self.taps_l[0]) + self.tank_b_delay_1.tap(self.taps_l[1])
                - self.tank_b_diff_2.tap(self.taps_l[2])
                + self.tank_b_delay_2.tap(self.taps_l[3])
                - self.tank_a_delay_1.tap(self.taps_l[4])
                - self.tank_a_diff_2.tap(self.taps_l[5])
                - self.tank_a_delay_2.tap(self.taps_l[6]));

        let out_r = 0.35
            * (self.tank_a_delay_1.tap(self.taps_r[0]) + self.tank_a_delay_1.tap(self.taps_r[1])
                - self.tank_a_diff_2.tap(self.taps_r[2])
                + self.tank_a_delay_2.tap(self.taps_r[3])
                - self.tank_b_delay_1.tap(self.taps_r[4])
                - self.tank_b_diff_2.tap(self.taps_r[5])
                - self.tank_b_delay_2.tap(self.taps_r[6]));

        (out_l, out_r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svf_bypass_is_bit_transparent() {
        let mut svf = StereoTptSvf::new(48_000);
        for &(l, r) in &[(0.123_456_7_f32, -0.765_432_1), (0.0, 0.999), (-0.5, 0.25)] {
            let (ol, or) = svf.process(l, r, 0.0, 0.8);
            assert_eq!(ol.to_bits(), l.to_bits());
            assert_eq!(or.to_bits(), r.to_bits());

            let (ol2, or2) = svf.process(l, r, 0.0049, 0.8);
            assert_eq!(ol2.to_bits(), l.to_bits());
            assert_eq!(or2.to_bits(), r.to_bits());
        }
    }

    #[test]
    fn svf_lpf_attenuates_highs_and_passes_lows() {
        let sr = 48_000_u32;
        let measure = |freq_hz: f64, knob: f32| -> f64 {
            let mut svf = StereoTptSvf::new(sr);
            let mut in_pow = 0.0_f64;
            let mut out_pow = 0.0_f64;
            for n in 0..12_000_usize {
                #[allow(clippy::cast_possible_truncation)]
                let s = (0.5 * (TAU * freq_hz * n as f64 / f64::from(sr)).sin()) as f32;
                let (ol, _) = svf.process(s, s, knob, 0.0);
                if n >= 4_000 {
                    in_pow += f64::from(s) * f64::from(s);
                    out_pow += f64::from(ol) * f64::from(ol);
                }
            }
            10.0 * (out_pow / in_pow).log10()
        };

        // Deep LPF (knob = -0.8 -> ~200 Hz): 60 Hz passes cleanly, 8 kHz is heavily cut.
        let low_db = measure(60.0, -0.8);
        let high_db = measure(8_000.0, -0.8);
        assert!(low_db > -1.5, "LPF cut 60 Hz too much: {low_db:.1} dB");
        assert!(high_db < -25.0, "LPF didn't cut 8 kHz: {high_db:.1} dB");

        // Deep HPF (knob = +0.7 -> ~1.7 kHz): 8 kHz passes cleanly, 60 Hz is heavily cut.
        let hp_low_db = measure(60.0, 0.7);
        let hp_high_db = measure(8_000.0, 0.7);
        assert!(
            hp_high_db > -1.5,
            "HPF cut 8 kHz too much: {hp_high_db:.1} dB"
        );
        assert!(hp_low_db < -25.0, "HPF didn't cut 60 Hz: {hp_low_db:.1} dB");
    }

    #[test]
    fn echo_produces_beat_synced_ping_pong_repeats_and_decays() {
        let sr = 48_000_u32;
        let mut echo = BeatSyncedEcho::new(sr);
        let bar_sec = 2.0_f64; // 120 BPM
        let delay = echo_delay_sec(bar_sec, EchoDivision::ThreeQuarter); // 0.375 s = 18,000 frames
        assert!((delay - 0.375).abs() < 1e-6);

        let total = sr as usize * 2;
        let mut out_l = Vec::with_capacity(total);
        let mut out_r = Vec::with_capacity(total);
        for n in 0..total {
            // Short 1 kHz burst in first 64 frames.
            #[allow(clippy::cast_possible_truncation)]
            let imp = if n < 64 {
                ((TAU * 1_000.0 * n as f64 / f64::from(sr)).sin() * 0.8) as f32
            } else {
                0.0
            };
            let (l, r) = echo.process(imp, imp, delay, 0.55);
            out_l.push(l);
            out_r.push(r);
        }

        let peak_in = |buf: &[f32], center: usize| -> f32 {
            buf[center.saturating_sub(200)..(center + 200).min(buf.len())]
                .iter()
                .map(|x| x.abs())
                .fold(0.0_f32, f32::max)
        };

        let d1 = 18_000_usize;
        let d2 = 36_000_usize;
        let d3 = 54_000_usize;
        let p1_l = peak_in(&out_l, d1);
        let p1_r = peak_in(&out_r, d1);
        let p2_l = peak_in(&out_l, d2);
        let p2_r = peak_in(&out_r, d2);
        let p3_l = peak_in(&out_l, d3);

        // Repeat 1 lands on Left, Repeat 2 bounces to Right, Repeat 3 decays back on Left.
        assert!(p1_l > 0.35, "repeat 1 L too quiet: {p1_l}");
        assert!(
            p1_l > p1_r * 2.0,
            "repeat 1 not left-biased: L={p1_l} R={p1_r}"
        );
        assert!(
            p2_r > p2_l * 1.5,
            "repeat 2 did not bounce right: L={p2_l} R={p2_r}"
        );
        assert!(
            p3_l < p1_l * 0.6,
            "repeats did not decay: p1={p1_l} p3={p3_l}"
        );

        // Reset clears tail completely.
        echo.reset();
        let (zl, zr) = echo.process(0.0, 0.0, delay, 0.55);
        assert_eq!(zl, 0.0);
        assert_eq!(zr, 0.0);
    }

    #[test]
    fn dattorro_plate_produces_stereo_tail_and_resets_cleanly() {
        let sr = 48_000_u32;
        let mut plate = DattorroPlate::new(sr);
        let mut energy_early = 0.0_f64;
        let mut energy_late = 0.0_f64;
        let mut lr_diff = 0.0_f64;

        for n in 0..sr as usize * 2 {
            #[allow(clippy::cast_possible_truncation)]
            let imp = if n < 128 {
                ((TAU * 1_200.0 * n as f64 / f64::from(sr)).sin() * 0.7) as f32
            } else {
                0.0
            };
            let (l, r) = plate.process(imp, imp, 0.72);
            assert!(l.is_finite() && r.is_finite(), "non-finite reverb output");
            if (2_400..24_000).contains(&n) {
                energy_early += f64::from(l * l + r * r);
                lr_diff += f64::from((l - r).abs());
            } else if n >= 72_000 {
                energy_late += f64::from(l * l + r * r);
            }
        }

        assert!(energy_early > 1.0, "plate tail too quiet: {energy_early}");
        assert!(
            lr_diff > 5.0,
            "plate output is not decorrelated stereo: {lr_diff}"
        );
        assert!(
            energy_late < energy_early * 0.4,
            "plate tail did not decay: early={energy_early} late={energy_late}"
        );

        plate.reset();
        for _ in 0..64 {
            let (l, r) = plate.process(0.0, 0.0, 0.72);
            assert_eq!(l, 0.0);
            assert_eq!(r, 0.0);
        }
    }
}
