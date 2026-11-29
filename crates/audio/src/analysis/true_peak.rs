//! True peak (ITU-R BS.1770-4 Annex 2), bit-identical to `ebur128`'s but
//! skipping the oversampling wherever it can't raise the peak.
//!
//! `ebur128` oversamples every sample with a 48-tap polyphase FIR: 4x below
//! 96 kHz, 2x below 192 kHz, and none above. This module uses the same
//! coefficients, computed the same way, and accumulates each output in the
//! same order, so every interpolated sample it computes is bit for bit the
//! one `ebur128` computes.
//!
//! The saving comes from a bound. An FIR output is a weighted sum of the
//! last `taps` inputs, so no output can exceed the largest input magnitude
//! in that window times `gain`, the largest sum of absolute coefficients
//! over the phases. When that bound (with a margin well above f32 rounding)
//! is at or below the running peak, no output in the block can raise it, and
//! the block is skipped. The filter has no feedback, so skipping keeps no
//! state out of date. Loud, peak-limited masters reach their peak early and
//! spend most of the track a little below it, which is where most blocks
//! are skipped.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "filter design on small indices, as ebur128 does it"
)]

use std::f64::consts::PI;

/// Taps of the interpolation filter across all phases, as in `ebur128`.
const TAPS: usize = 48;
/// Output frames per gating block. Smaller blocks skip more often: on 39
/// library files, 8 measured fastest, ahead of 16, 32, 64, and 128.
const BLOCK: usize = 8;
/// Slack on the bound, far above the f32 rounding of a 24-term sum
/// (about 1e-6 relative), so a skip never drops a real peak.
const BOUND_MARGIN: f32 = 1.0 + 1.0e-4;

pub(crate) struct TruePeak {
    /// Oversampling factor and taps per phase, or `None` at 192 kHz and up,
    /// where `ebur128` reports the sample peak.
    filter: Option<Filter>,
    /// The last `taps - 1` inputs per channel, oldest first.
    history: Vec<Vec<f32>>,
    peaks: Vec<f32>,
    work: Vec<f32>,
}

struct Filter {
    factor: usize,
    taps: usize,
    /// `coeffs[t * factor + p]` weighs the input `t` samples back for
    /// output phase `p`.
    coeffs: Vec<f32>,
    /// Largest output a full-scale window can produce, with margin.
    gain: f32,
}

impl Filter {
    fn new(factor: usize) -> Self {
        let taps = TAPS / factor;
        // The coefficient formula from ebur128's `InterpF::new`.
        let window = TAPS as f64;
        let coeffs: Vec<f32> = (0..TAPS)
            .map(|j| {
                let j = j as f64;
                let w = 0.5 * (1.0 - f64::cos(2.0 * PI * j / window));
                let m = j - window / 2.0;
                let x = m * PI / factor as f64;
                (if m.abs() > 0.000_001 {
                    w * x.sin() / x
                } else {
                    w
                }) as f32
            })
            .collect();
        let gain = (0..factor)
            .map(|p| (0..taps).map(|t| coeffs[t * factor + p].abs()).sum::<f32>())
            .fold(0.0, f32::max);
        Self {
            factor,
            taps,
            coeffs,
            gain: gain * BOUND_MARGIN,
        }
    }
}

impl TruePeak {
    pub fn new(sample_rate: u32, channels: usize) -> Self {
        let filter = if sample_rate < 96_000 {
            Some(Filter::new(4))
        } else if sample_rate < 192_000 {
            Some(Filter::new(2))
        } else {
            None
        };
        let keep = filter.as_ref().map_or(0, |f| f.taps - 1);
        Self {
            filter,
            history: vec![vec![0.0; keep]; channels],
            peaks: vec![0.0; channels],
            work: Vec::new(),
        }
    }

    pub fn channels(&self) -> usize {
        self.peaks.len()
    }

    /// Adds interleaved frames with [`Self::channels`] channels.
    pub fn push(&mut self, samples: &[f32]) {
        let Some(filter) = &self.filter else {
            return;
        };
        let channels = self.peaks.len();
        for (c, (history, peak)) in self.history.iter_mut().zip(&mut self.peaks).enumerate() {
            self.work.clear();
            self.work.extend_from_slice(history);
            self.work
                .extend(samples.iter().skip(c).step_by(channels).copied());
            *peak = match filter.factor {
                4 => scan::<4, { TAPS / 4 }>(&self.work, &filter.coeffs, filter.gain, *peak),
                _ => scan::<2, { TAPS / 2 }>(&self.work, &filter.coeffs, filter.gain, *peak),
            };
            let keep = history.len();
            history.copy_from_slice(&self.work[self.work.len() - keep..]);
        }
    }

    /// True peak per channel, linear, never below `sample_peaks` (as
    /// `ebur128::EbuR128::true_peak` reports it).
    pub fn finish(&self, sample_peaks: &[f32]) -> Vec<f64> {
        self.peaks
            .iter()
            .zip(sample_peaks)
            .map(|(&tp, &sp)| f64::from(tp.max(sp)))
            .collect()
    }
}

/// Raises `peak` to the largest interpolated magnitude for every input in
/// `x` after the first `T - 1`, which are history.
fn scan<const F: usize, const T: usize>(
    x: &[f32],
    coeffs: &[f32],
    gain: f32,
    mut peak: f32,
) -> f32 {
    let mut h = [[0.0_f32; F]; T];
    for (t, row) in h.iter_mut().enumerate() {
        row.copy_from_slice(&coeffs[t * F..(t + 1) * F]);
    }
    let first = T - 1;
    let mut start = first;
    while start < x.len() {
        let end = (start + BLOCK).min(x.len());
        let loudest = x[start - first..end]
            .iter()
            .fold(0.0_f32, |m, s| m.max(s.abs()));
        if loudest * gain > peak {
            for n in start..end {
                let mut out = [0.0_f32; F];
                // Newest input first, as ebur128's rolling buffer orders it.
                for (t, row) in h.iter().enumerate() {
                    let input = x[n - t];
                    for (o, &c) in out.iter_mut().zip(row) {
                        *o += input * c;
                    }
                }
                for o in out {
                    let o = o.abs();
                    if o > peak {
                        peak = o;
                    }
                }
            }
        }
        start = end;
    }
    peak
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic noise with bursts, so blocks are both skipped and not.
    fn signal(frames: usize, channels: usize, seed: u32) -> Vec<f32> {
        let mut state = seed;
        (0..frames * channels)
            .map(|i| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (state >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0;
                let envelope = if (i / 4000) % 3 == 0 { 0.98 } else { 0.4 };
                noise * envelope
            })
            .collect()
    }

    fn reference(samples: &[f32], channels: usize, rate: u32) -> Vec<f64> {
        let mut meter = ebur128::EbuR128::new(
            channels as u32,
            rate,
            ebur128::Mode::TRUE_PEAK | ebur128::Mode::SAMPLE_PEAK,
        )
        .expect("meter");
        for chunk in samples.chunks(1000 * channels) {
            meter.add_frames_f32(chunk).expect("add");
        }
        (0..channels as u32)
            .map(|c| meter.true_peak(c).expect("peak"))
            .collect()
    }

    fn ours(samples: &[f32], channels: usize, rate: u32, chunk: usize) -> Vec<f64> {
        let mut meter = TruePeak::new(rate, channels);
        let mut sample_peaks = vec![0.0_f32; channels];
        for block in samples.chunks(chunk * channels) {
            meter.push(block);
            for frame in block.chunks_exact(channels) {
                for (p, s) in sample_peaks.iter_mut().zip(frame) {
                    *p = p.max(s.abs());
                }
            }
        }
        meter.finish(&sample_peaks)
    }

    #[test]
    fn matches_ebur128_bit_for_bit() {
        for (rate, channels) in [
            (44_100, 2),
            (48_000, 1),
            (96_000, 2),
            (192_000, 2),
            (44_100, 6),
        ] {
            let samples = signal(30_000, channels, rate);
            let expected = reference(&samples, channels, rate);
            for chunk in [1, 7, 1152, 4096] {
                assert_eq!(
                    ours(&samples, channels, rate, chunk),
                    expected,
                    "{rate} Hz, {channels} ch, {chunk}-frame pushes"
                );
            }
        }
    }

    #[test]
    fn finds_an_intersample_peak_above_the_sample_peak() {
        // A sine at a quarter of the rate, phased so samples miss the crest.
        let rate = 48_000;
        let samples: Vec<f32> = (0..4800)
            .map(|i| (0.5 * (std::f64::consts::FRAC_PI_2 * f64::from(i) + 0.785).sin()) as f32)
            .collect();
        let peaks = ours(&samples, 1, rate, 512);
        assert_eq!(peaks, reference(&samples, 1, rate));
        let sample_peak = samples.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(peaks[0] > f64::from(sample_peak));
    }
}
