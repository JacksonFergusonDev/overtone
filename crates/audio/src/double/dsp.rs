//! Real-time DJ isolator EQ, drop loudness measurement, and master soft-knee limiting.
//!
//! - [`ThreeBandIsolator`]: 4th-order Linkwitz-Riley (24 dB/octave) 3-band stereo
//!   crossover at `220 Hz` and `2,800 Hz` with 2nd-order all-pass phase compensation
//!   on the Low band so unity gains (`1.0, 1.0, 1.0`) sum to `0.00 dB` across the
//!   entire spectrum without comb filtering, plus per-sample gain smoothing so
//!   instant bass-owner flips (`X`) and solos (`A`/`B`) never click.
//! - [`SoftLimiter`]: stereo-linked soft-knee master peak limiter above `-1.0 dBFS`
//!   with `-0.1 dBFS` ceiling.
//! - [`measure_window_lufs`] and [`trim_db_for_lufs`]: ITU-R BS.1770-4 integrated
//!   loudness over a decoded drop slice (`ebur128`) and bounded deck gain trim.

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use ebur128::{EbuR128, Mode};

/// Low/Mid Linkwitz-Riley crossover frequency in Hz (isolates kick & sub-bass).
pub const LOW_MID_CROSSOVER_HZ: f64 = 220.0;
/// Mid/High Linkwitz-Riley crossover frequency in Hz (separates vocals/leads from hats/air).
pub const MID_HIGH_CROSSOVER_HZ: f64 = 2_800.0;

/// Common target drop loudness per deck before isolator summing.
pub const TARGET_DROP_LUFS: f32 = -12.0;
/// Maximum upward loudness boost applied to quiet masters.
pub const MAX_TRIM_BOOST_DB: f32 = 9.0;
/// Maximum downward loudness attenuation applied to hot masters.
pub const MAX_TRIM_CUT_DB: f32 = -18.0;

/// Direct-Form II Transposed stereo biquad filter (`f64` coefficients and state).
#[derive(Debug, Clone, Copy, Default)]
struct StereoBiquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1_l: f64,
    z2_l: f64,
    z1_r: f64,
    z2_r: f64,
}

impl StereoBiquad {
    fn butterworth_lowpass(cutoff_hz: f64, sample_rate: f64) -> Self {
        let k = (PI * (cutoff_hz / sample_rate).clamp(1e-4, 0.49)).tan();
        let k2 = k * k;
        let sqrt2_k = std::f64::consts::SQRT_2 * k;
        let norm = 1.0 / (1.0 + sqrt2_k + k2);
        let b0 = k2 * norm;
        Self {
            b0,
            b1: 2.0 * b0,
            b2: b0,
            a1: 2.0 * (k2 - 1.0) * norm,
            a2: (1.0 - sqrt2_k + k2) * norm,
            ..Self::default()
        }
    }

    fn butterworth_highpass(cutoff_hz: f64, sample_rate: f64) -> Self {
        let k = (PI * (cutoff_hz / sample_rate).clamp(1e-4, 0.49)).tan();
        let k2 = k * k;
        let sqrt2_k = std::f64::consts::SQRT_2 * k;
        let norm = 1.0 / (1.0 + sqrt2_k + k2);
        let b0 = norm;
        Self {
            b0,
            b1: -2.0 * b0,
            b2: b0,
            a1: 2.0 * (k2 - 1.0) * norm,
            a2: (1.0 - sqrt2_k + k2) * norm,
            ..Self::default()
        }
    }

    /// 2nd-order all-pass matching `LP4(f) + HP4(f)` phase (`Q = 1 / sqrt(2)`).
    fn lr4_allpass(cutoff_hz: f64, sample_rate: f64) -> Self {
        let _ = FRAC_1_SQRT_2;
        let k = (PI * (cutoff_hz / sample_rate).clamp(1e-4, 0.49)).tan();
        let k2 = k * k;
        let sqrt2_k = std::f64::consts::SQRT_2 * k;
        let norm = 1.0 / (1.0 + sqrt2_k + k2);
        let a1 = 2.0 * (k2 - 1.0) * norm;
        let a2 = (1.0 - sqrt2_k + k2) * norm;
        Self {
            b0: a2,
            b1: a1,
            b2: 1.0,
            a1,
            a2,
            ..Self::default()
        }
    }

    fn reset(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }

    #[inline]
    fn process(&mut self, l: f64, r: f64) -> (f64, f64) {
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;

        (out_l, out_r)
    }
}

/// Target linear gains for the 3 isolator bands plus overall deck fader/trim.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckGains {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    pub fader: f32,
}

impl Default for DeckGains {
    fn default() -> Self {
        Self {
            low: 1.0,
            mid: 1.0,
            high: 1.0,
            fader: 1.0,
        }
    }
}

/// How much of a steady tone at `hz` [`ThreeBandIsolator`] lets through at
/// `gains`, fader included. The three bands come out in phase, so their
/// magnitudes add.
pub(super) fn isolator_gain(hz: f64, gains: DeckGains, sample_rate: f64) -> f64 {
    // A 4th-order Linkwitz-Riley low-pass, warped as the bilinear transform does.
    let low_pass = |crossover: f64| {
        let r = (PI * hz / sample_rate).tan() / (PI * crossover / sample_rate).tan();
        1.0 / (1.0 + r.powi(4))
    };
    let (low, mid) = (
        low_pass(LOW_MID_CROSSOVER_HZ),
        low_pass(MID_HIGH_CROSSOVER_HZ),
    );
    let rest = mid * f64::from(gains.mid) + (1.0 - mid) * f64::from(gains.high);
    (low * f64::from(gains.low) + (1.0 - low) * rest) * f64::from(gains.fader)
}

/// 3-band 24 dB/octave Linkwitz-Riley stereo isolator with smoothed band gains.
#[derive(Debug, Clone)]
pub struct ThreeBandIsolator {
    lp_low_1: StereoBiquad,
    lp_low_2: StereoBiquad,
    ap_low_hi: StereoBiquad,
    hp_low_1: StereoBiquad,
    hp_low_2: StereoBiquad,
    lp_hi_1: StereoBiquad,
    lp_hi_2: StereoBiquad,
    hp_hi_1: StereoBiquad,
    hp_hi_2: StereoBiquad,
    smooth_alpha: f32,
    cur: DeckGains,
}

impl ThreeBandIsolator {
    pub fn new(sample_rate: u32) -> Self {
        let sr = f64::from(sample_rate.max(8_000));
        // ~6 ms time constant for click-free bass swaps and solos.
        #[allow(clippy::cast_possible_truncation)]
        let smooth_alpha = (1.0 - (-1.0 / (0.006 * sr)).exp()) as f32;
        Self {
            lp_low_1: StereoBiquad::butterworth_lowpass(LOW_MID_CROSSOVER_HZ, sr),
            lp_low_2: StereoBiquad::butterworth_lowpass(LOW_MID_CROSSOVER_HZ, sr),
            ap_low_hi: StereoBiquad::lr4_allpass(MID_HIGH_CROSSOVER_HZ, sr),
            hp_low_1: StereoBiquad::butterworth_highpass(LOW_MID_CROSSOVER_HZ, sr),
            hp_low_2: StereoBiquad::butterworth_highpass(LOW_MID_CROSSOVER_HZ, sr),
            lp_hi_1: StereoBiquad::butterworth_lowpass(MID_HIGH_CROSSOVER_HZ, sr),
            lp_hi_2: StereoBiquad::butterworth_lowpass(MID_HIGH_CROSSOVER_HZ, sr),
            hp_hi_1: StereoBiquad::butterworth_highpass(MID_HIGH_CROSSOVER_HZ, sr),
            hp_hi_2: StereoBiquad::butterworth_highpass(MID_HIGH_CROSSOVER_HZ, sr),
            smooth_alpha,
            cur: DeckGains::default(),
        }
    }

    /// Resets filter state and snaps smoothed gains to `initial` (used after a seek).
    pub fn reset(&mut self, initial: DeckGains) {
        self.lp_low_1.reset();
        self.lp_low_2.reset();
        self.ap_low_hi.reset();
        self.hp_low_1.reset();
        self.hp_low_2.reset();
        self.lp_hi_1.reset();
        self.lp_hi_2.reset();
        self.hp_hi_1.reset();
        self.hp_hi_2.reset();
        self.cur = initial;
    }

    #[inline]
    pub fn process_frame(&mut self, in_l: f32, in_r: f32, target: DeckGains) -> (f32, f32) {
        let a = self.smooth_alpha;
        self.cur.low += a * (target.low - self.cur.low);
        self.cur.mid += a * (target.mid - self.cur.mid);
        self.cur.high += a * (target.high - self.cur.high);
        self.cur.fader += a * (target.fader - self.cur.fader);

        let l = f64::from(in_l);
        let r = f64::from(in_r);

        let (low_l, low_r) = self.lp_low_1.process(l, r);
        let (low_l, low_r) = self.lp_low_2.process(low_l, low_r);
        let (low_l, low_r) = self.ap_low_hi.process(low_l, low_r);

        let (rest_l, rest_r) = self.hp_low_1.process(l, r);
        let (rest_l, rest_r) = self.hp_low_2.process(rest_l, rest_r);

        let (mid_l, mid_r) = self.lp_hi_1.process(rest_l, rest_r);
        let (mid_l, mid_r) = self.lp_hi_2.process(mid_l, mid_r);

        let (hi_l, hi_r) = self.hp_hi_1.process(rest_l, rest_r);
        let (hi_l, hi_r) = self.hp_hi_2.process(hi_l, hi_r);

        let gl = f64::from(self.cur.low);
        let gm = f64::from(self.cur.mid);
        let gh = f64::from(self.cur.high);
        let gf = f64::from(self.cur.fader);

        #[allow(clippy::cast_possible_truncation)]
        let out_l = ((low_l * gl + mid_l * gm + hi_l * gh) * gf) as f32;
        #[allow(clippy::cast_possible_truncation)]
        let out_r = ((low_r * gl + mid_r * gm + hi_r * gh) * gf) as f32;
        (out_l, out_r)
    }
}

/// Stereo-linked soft-knee master peak limiter above `-1.0 dBFS` (`0.89125`)
/// with a `-0.1 dBFS` (`0.98855`) ceiling.
#[derive(Debug, Clone)]
pub struct SoftLimiter {
    env: f32,
    attack_coeff: f32,
    release_coeff: f32,
}

impl SoftLimiter {
    /// `-1.0 dBFS` linear threshold where gain reduction begins.
    const THRESHOLD: f32 = 0.891_250_9;
    /// `-0.1 dBFS` target ceiling.
    const CEILING: f32 = 0.988_553_1;

    pub fn new(sample_rate: u32) -> Self {
        let sr = f64::from(sample_rate.max(8_000));
        #[allow(clippy::cast_possible_truncation)]
        let attack_coeff = (-1.0 / (0.0004 * sr)).exp() as f32;
        #[allow(clippy::cast_possible_truncation)]
        let release_coeff = (-1.0 / (0.060 * sr)).exp() as f32;
        Self {
            env: 0.0,
            attack_coeff,
            release_coeff,
        }
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
    }

    #[inline]
    pub fn process_frame(&mut self, l: f32, r: f32) -> (f32, f32) {
        let l = if l.is_finite() { l } else { 0.0 };
        let r = if r.is_finite() { r } else { 0.0 };
        let peak = l.abs().max(r.abs());
        if peak > self.env {
            self.env = self.attack_coeff * self.env + (1.0 - self.attack_coeff) * peak;
        } else {
            self.env = self.release_coeff * self.env + (1.0 - self.release_coeff) * peak;
        }

        let gain = if self.env <= Self::THRESHOLD {
            1.0
        } else {
            // Soft asymptotic compression toward CEILING, then envelope attenuation.
            let excess = self.env - Self::THRESHOLD;
            let headroom = Self::CEILING - Self::THRESHOLD;
            let compressed = Self::THRESHOLD + headroom * (excess / headroom).tanh();
            (compressed / self.env).min(1.0)
        };

        (soft_ceiling(l * gain), soft_ceiling(r * gain))
    }
}

/// Instantaneous zero-overshoot guard above `-1.0 dBFS` catching sub-attack micro-peaks.
#[inline]
fn soft_ceiling(x: f32) -> f32 {
    let abs = x.abs();
    if abs <= SoftLimiter::THRESHOLD {
        return x;
    }
    let headroom = SoftLimiter::CEILING - SoftLimiter::THRESHOLD;
    let mapped =
        SoftLimiter::THRESHOLD + headroom * ((abs - SoftLimiter::THRESHOLD) / headroom).tanh();
    mapped.copysign(x)
}

/// Converts decibels to linear amplitude multiplier.
#[inline]
pub fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// Computes bounded trim gain (in dB) to move `drop_lufs` to [`TARGET_DROP_LUFS`].
pub fn trim_db_for_lufs(drop_lufs: f32) -> f32 {
    if !drop_lufs.is_finite() || drop_lufs <= -60.0 {
        return 0.0;
    }
    (TARGET_DROP_LUFS - drop_lufs).clamp(MAX_TRIM_CUT_DB, MAX_TRIM_BOOST_DB)
}

/// Measures ITU-R BS.1770-4 integrated loudness (in LUFS) over an interleaved stereo slice.
/// Falls back to K-approximated RMS if gated loudness cannot be computed (for very short slices).
pub fn measure_window_lufs(interleaved_stereo: &[f32], sample_rate: u32) -> Option<f32> {
    let frames = interleaved_stereo.len() / 2;
    if frames == 0 {
        return None;
    }
    if let Ok(mut meter) = EbuR128::new(2, sample_rate.max(8_000), Mode::I)
        && meter
            .add_frames_f32(&interleaved_stereo[..frames * 2])
            .is_ok()
        && let Ok(lufs) = meter.loudness_global()
        && lufs.is_finite()
        && lufs > -65.0
    {
        #[allow(clippy::cast_possible_truncation)]
        return Some(lufs as f32);
    }

    let sum_sq: f64 = interleaved_stereo[..frames * 2]
        .iter()
        .map(|&s| {
            let v = f64::from(s);
            v * v
        })
        .sum();
    let mean_sq = sum_sq / (frames * 2) as f64;
    if mean_sq <= 1e-10 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    Some((-0.691 + 10.0 * mean_sq.log10()) as f32)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    #[test]
    fn unity_gains_sum_flat_across_audible_band() {
        let sr = 48_000_u32;
        // Test across low, crossover 1 (220 Hz), mid, crossover 2 (2800 Hz), and high frequencies.
        for freq in [40.0, 110.0, 220.0, 800.0, 2_800.0, 8_000.0, 16_000.0] {
            let mut iso = ThreeBandIsolator::new(sr);
            iso.reset(DeckGains::default());
            let frames = 12_000_usize;
            // 7,200 measured frames (0.15 s) is an exact integer number of half-cycles for every test frequency.
            let settle = 4_800_usize;
            let mut in_pow = 0.0_f64;
            let mut out_pow = 0.0_f64;
            for n in 0..frames {
                #[allow(clippy::cast_possible_truncation)]
                let s = (0.5 * (TAU * freq * n as f64 / f64::from(sr)).sin()) as f32;
                let (ol, or) = iso.process_frame(s, -s, DeckGains::default());
                if n >= settle {
                    in_pow += f64::from(s) * f64::from(s);
                    out_pow += f64::from(ol) * f64::from(ol);
                    assert!((ol + or).abs() < 1e-5, "L/R symmetry broken at {freq} Hz");
                }
            }
            let diff_db = 10.0 * (out_pow / in_pow).log10();
            assert!(
                diff_db.abs() < 0.02,
                "LR4 unity sum at {freq} Hz deviated by {diff_db:.4} dB"
            );
        }
    }

    #[test]
    fn full_low_kill_attenuates_sub_bass_by_more_than_35_db() {
        let sr = 48_000_u32;
        let gains = DeckGains {
            low: 0.0,
            mid: 1.0,
            high: 1.0,
            fader: 1.0,
        };
        let mut iso = ThreeBandIsolator::new(sr);
        iso.reset(gains);
        let frames = 12_000_usize;
        let settle = 4_000_usize;
        let mut in_pow = 0.0_f64;
        let mut out_pow = 0.0_f64;
        for n in 0..frames {
            #[allow(clippy::cast_possible_truncation)]
            let sub = (0.5 * (TAU * 55.0 * n as f64 / f64::from(sr)).sin()) as f32;
            let (ol, _) = iso.process_frame(sub, sub, gains);
            if n >= settle {
                in_pow += f64::from(sub) * f64::from(sub);
                out_pow += f64::from(ol) * f64::from(ol);
            }
        }
        let atten_db = 10.0 * (out_pow / in_pow).log10();
        assert!(
            atten_db < -38.0,
            "expected >38 dB sub kill at 55 Hz, got {atten_db:.1} dB"
        );
    }

    #[test]
    fn soft_limiter_is_transparent_below_threshold_and_bounds_hot_peaks() {
        let mut lim = SoftLimiter::new(48_000);
        // Quiet signal passes unchanged.
        let (l, r) = lim.process_frame(0.4, -0.3);
        assert!((l - 0.4).abs() < 1e-6);
        assert!((r + 0.3).abs() < 1e-6);

        // +6 dB hot sum never exceeds the -0.1 dBFS ceiling.
        for n in 0..4_800 {
            #[allow(clippy::cast_possible_truncation)]
            let hot = (1.8 * (TAU * 100.0 * f64::from(n) / 48_000.0).sin()) as f32;
            let (ol, or) = lim.process_frame(hot, -hot);
            assert!(ol.abs() <= SoftLimiter::CEILING + 1e-4, "clipped: {ol}");
            assert!(or.abs() <= SoftLimiter::CEILING + 1e-4, "clipped: {or}");
        }
    }

    #[test]
    fn loudness_measurement_and_trim_clamp_cleanly() {
        let sr = 48_000_u32;
        let signal: Vec<f32> = (0..sr as usize * 2)
            .flat_map(|n| {
                #[allow(clippy::cast_possible_truncation)]
                let s = (0.25 * (TAU * 440.0 * n as f64 / f64::from(sr)).sin()) as f32;
                [s, s]
            })
            .collect();
        let lufs = measure_window_lufs(&signal, sr).expect("lufs");
        assert!(lufs < -10.0 && lufs > -20.0, "unexpected LUFS: {lufs}");
        assert!((trim_db_for_lufs(-6.0) - (-6.0)).abs() < 1e-4);
        assert!((trim_db_for_lufs(-30.0) - MAX_TRIM_BOOST_DB).abs() < 1e-4);
        assert!((trim_db_for_lufs(-80.0)).abs() < 1e-4);
    }
}
