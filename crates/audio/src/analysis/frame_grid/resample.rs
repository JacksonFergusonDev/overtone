//! Converts captured segments between sample rates so that the grid of a
//! decode that was resampled or upsampled afterwards can be searched at its
//! own rate.
//!
//! The segments start at instants both rates sample (every 147 samples at
//! 44.1 kHz is every 160 at 48 kHz; every 320 samples at 96 kHz is every 147
//! at 44.1 kHz), so a converted segment lines up with the samples the decoder
//! put out. A frame grid needs that: half a sample off fills its zeros.

use std::f64::consts::PI;

use super::{SEGMENT_LEN, Segment};

/// Input samples taken on each side of an output sample.
const HALF_TAPS: usize = 48;
/// Cutoff of the low-pass, as a share of the lower rate's Nyquist. Only lines
/// up to 16 kHz are counted, far below it.
const CUTOFF: f64 = 0.97;
/// Kaiser window shape, about 100 dB of stop-band attenuation.
const BETA: f64 = 10.0;

/// Sample rates a file at `rate` may have been converted from, among the two
/// standard rates that MP3 and AAC encodes use (44.1 and 48 kHz).
pub(super) fn resample_targets(rate: u32) -> &'static [u32] {
    match rate {
        48_000 => &[44_100],
        44_100 => &[48_000],
        88_200 | 96_000 => &[44_100, 48_000],
        _ => &[],
    }
}

/// `segments` converted from `from` to `to`, each cut to [`SEGMENT_LEN`].
/// Segments too short to fill one are left out.
pub(super) fn convert(segments: &[Segment], from: u32, to: u32) -> Vec<Segment> {
    let divisor = gcd(from, to);
    // Output sample `n` lies at input position `n * down / up`.
    let (up, down) = ((to / divisor) as usize, (from / divisor) as usize);
    let table = phases(up, down);
    segments
        .iter()
        .filter_map(|segment| {
            // The first input sample that an output sample falls on, leaving
            // room for the filter before it.
            let mut first = (down - (segment.start % down as u64) as usize) % down;
            while first < HALF_TAPS {
                first += down;
            }
            let last = first + ((SEGMENT_LEN - 1) * down) / up + HALF_TAPS + 1;
            if last >= segment.samples.len() {
                return None;
            }
            let samples = (0..SEGMENT_LEN)
                .map(|n| {
                    let position = n * down;
                    let at = first + position / up;
                    let taps = &table[position % up];
                    let input = &segment.samples[at + 1 - HALF_TAPS..=at + HALF_TAPS];
                    taps.iter().zip(input).map(|(&t, &v)| t * v).sum()
                })
                .collect();
            Some(Segment {
                start: (segment.start + first as u64) / down as u64 * up as u64,
                samples,
            })
        })
        .collect()
}

/// The filter's taps for each of the `up` fractional positions.
fn phases(up: usize, down: usize) -> Vec<Vec<f32>> {
    let cutoff = CUTOFF * (up as f64 / down as f64).min(1.0);
    let norm = bessel_i0(BETA);
    (0..up)
        .map(|phase| {
            let offset = phase as f64 / up as f64;
            (0..2 * HALF_TAPS)
                .map(|tap| {
                    let x = tap as f64 + 1.0 - HALF_TAPS as f64 - offset;
                    let sinc = if x == 0.0 {
                        cutoff
                    } else {
                        (PI * cutoff * x).sin() / (PI * x)
                    };
                    let edge = x / HALF_TAPS as f64;
                    let window = bessel_i0(BETA * (1.0 - edge * edge).max(0.0).sqrt()) / norm;
                    (sinc * window) as f32
                })
                .collect()
        })
        .collect()
}

/// Zeroth-order modified Bessel function of the first kind.
fn bessel_i0(x: f64) -> f64 {
    let half = x / 2.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..40 {
        term *= (half / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    fn tones(seconds: f64) -> f64 {
        0.3 * (TAU * 997.0 * seconds).sin() + 0.2 * (TAU * 9_001.0 * seconds).sin()
    }

    #[test]
    fn a_converted_segment_lines_up_with_the_other_rates_samples() {
        for (from, to, len) in [
            (48_000, 44_100, 9_600),
            (44_100, 48_000, 9_600),
            (96_000, 44_100, 20_000),
            (96_000, 48_000, 20_000),
            (88_200, 44_100, 20_000),
        ] {
            let start = 65_536_u64 + 7;
            let segment = Segment {
                start,
                samples: (0..len)
                    .map(|n| tones((start + n) as f64 / f64::from(from)) as f32)
                    .collect(),
            };
            let converted = convert(&[segment], from, to);
            let [out] = converted.as_slice() else {
                panic!("one segment from {from} to {to}");
            };
            assert_eq!(out.samples.len(), SEGMENT_LEN);
            for (n, &value) in out.samples.iter().enumerate() {
                let expected = tones((out.start + n as u64) as f64 / f64::from(to));
                let error = (f64::from(value) - expected).abs();
                assert!(error < 1e-4, "{from} to {to}, sample {n}: off by {error}");
            }
        }
    }

    #[test]
    fn a_segment_too_short_to_convert_is_left_out() {
        let segment = Segment {
            start: 0,
            samples: vec![0.1; SEGMENT_LEN],
        };
        assert!(convert(&[segment], 48_000, 44_100).is_empty());
    }

    #[test]
    fn supported_rates_map_to_their_conversion_targets() {
        assert_eq!(resample_targets(44_100), &[48_000]);
        assert_eq!(resample_targets(48_000), &[44_100]);
        assert_eq!(resample_targets(88_200), &[44_100, 48_000]);
        assert_eq!(resample_targets(96_000), &[44_100, 48_000]);
        assert_eq!(resample_targets(32_000), &[] as &[u32]);
    }
}
