// Ported from LibKeyFinder 2.2.8, src/lowpassfilter.cpp, the low-pass and
// downsampling half of src/keyfinder.cpp (`preprocess`), and
// src/audiodata.cpp (`downsample`) (https://github.com/mixxxdj/libkeyfinder).
//
//   Copyright 2011-2015 Ibrahim Sha'ath
//
//   The low pass filter implementation is based on the work of Tony Fisher,
//   as shown at http://www-users.cs.york.ac.uk/~fisher/mkfilter/
//
//   LibKeyFinder is free software: you can redistribute it and/or modify
//   it under the terms of the GNU General Public License as published by
//   the Free Software Foundation, either version 3 of the License, or
//   (at your option) any later version.
//
// Rust port for Overtone, distributed under GPL-3.0-only. See
// THIRD-PARTY-NOTICES.md.

//! The FIR low-pass filter and the decimation that follow it.
//!
//! Upstream filters the whole track in place and then keeps every
//! `factor`th sample. [`Downsampler`] produces the same samples as audio
//! streams in: it computes only the outputs it keeps, and holds each one
//! back until it knows whether the track's end (where upstream trims the
//! samples that don't fill a whole `factor` and zero-pads) is within reach.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    reason = "sample indices and filter sizes are small and non-negative"
)]

use realfft::RealFftPlanner;
use realfft::num_complex::Complex;

use super::window::hamming;

/// Filter order and design FFT size `KeyFinder::preprocess` uses.
pub(super) const ORDER: usize = 160;
pub(super) const DESIGN_FFT_SIZE: usize = 2048;
const DELAY: usize = ORDER / 2;
const IMPULSE_LENGTH: usize = ORDER + 1;

/// A windowed-sinc FIR low-pass filter.
pub(super) struct LowPassFilter {
    pub(super) coefficients: [f64; IMPULSE_LENGTH],
    pub(super) gain: f64,
}

impl LowPassFilter {
    /// Upstream's `LowPassFilterPrivate` constructor: an ideal brick wall in
    /// the frequency domain, inverse-transformed, centred, and Hamming
    /// windowed.
    pub(super) fn new(frame_rate: u32, corner_frequency: f64) -> Self {
        let n = DESIGN_FFT_SIZE;
        let cutoff_point = corner_frequency / f64::from(frame_rate);
        let tau = 0.5 / cutoff_point;
        // Upstream fills all n inputs (mirroring index i to n - i - 1), but a
        // complex-to-real transform reads only the first n / 2 + 1. Of the
        // mirrored half, that is index n / 2, set from i = n / 2 - 1.
        let input = |i: usize| {
            if i as f64 / n as f64 <= cutoff_point {
                tau
            } else {
                0.0
            }
        };
        let mut spectrum: Vec<Complex<f64>> =
            (0..n / 2).map(|i| Complex::new(input(i), 0.0)).collect();
        spectrum.push(Complex::new(input(n / 2 - 1), 0.0));
        let mut time = vec![0.0; n];
        RealFftPlanner::<f64>::new()
            .plan_fft_inverse(n)
            .process(&mut spectrum, &mut time)
            .expect("buffer sizes match the plan");

        let mut coefficients = [0.0; IMPULSE_LENGTH];
        let centre = ORDER / 2;
        let mut gain = 0.0;
        for (i, slot) in coefficients.iter_mut().enumerate() {
            let index = (n - centre + i) % n;
            // `InverseFftAdapter::getOutput` normalises by the frame size.
            let coefficient = time[index] / n as f64;
            let coefficient = coefficient * hamming(i, IMPULSE_LENGTH);
            *slot = coefficient;
            gain += coefficient;
        }
        Self { coefficients, gain }
    }
}

/// `KeyFinder::preprocess` for a whole track, fed block by block.
pub(super) struct Downsampler {
    filter: LowPassFilter,
    factor: usize,
    /// Input divided by the filter gain, preceded by `DELAY` zeros:
    /// `padded[m]` is input sample `m - DELAY`. Starts at absolute index
    /// `offset`.
    padded: Vec<f64>,
    offset: usize,
    /// Input samples seen so far.
    seen: usize,
    /// Index of the next filtered input sample to keep, a multiple of
    /// `factor`.
    next_out: usize,
}

impl Downsampler {
    pub(super) fn new(frame_rate: u32, corner_frequency: f64, factor: usize) -> Self {
        Self {
            filter: LowPassFilter::new(frame_rate, corner_frequency),
            factor,
            padded: vec![0.0; DELAY],
            offset: 0,
            seen: 0,
            next_out: 0,
        }
    }

    /// Filters and decimates `input`, appending finished samples to `out`.
    pub(super) fn push(&mut self, input: &[f32], out: &mut Vec<f64>) {
        let gain = self.filter.gain;
        self.padded
            .extend(input.iter().map(|&s| f64::from(s) / gain));
        self.seen += input.len();
        // An output at n reads input up to n + DELAY. Upstream trims the
        // track to a multiple of `factor` and reads zeros past that, and the
        // trimmed end is more than `seen - factor` once the track ends, so
        // outputs whose window ends before `seen - factor` are final now.
        let ready = self.seen.saturating_sub(DELAY + self.factor);
        self.emit_until(ready, out);
    }

    /// Emits the outputs that remain at the end of the track.
    pub(super) fn finish(mut self, out: &mut Vec<f64>) {
        let trimmed = self.seen - self.seen % self.factor;
        // Drop the samples upstream sets aside as the remainder (its final
        // flush filters them but never uses the result), then zero-pad.
        self.padded.truncate(trimmed + DELAY - self.offset);
        self.padded.resize(trimmed + ORDER + 1 - self.offset, 0.0);
        self.emit_until(trimmed, out);
    }

    /// Computes every kept output before index `end`. Four outputs run side
    /// by side so the four sums overlap in the pipeline; each sums in
    /// upstream's order, with a fused multiply-add as clang compiles it.
    fn emit_until(&mut self, end: usize, out: &mut Vec<f64>) {
        let c = &self.filter.coefficients;
        let f = self.factor;
        while self.next_out + 3 * f < end {
            let base = self.next_out - self.offset;
            let (mut s0, mut s1, mut s2, mut s3) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
            let w0 = &self.padded[base..base + IMPULSE_LENGTH];
            let w1 = &self.padded[base + f..base + f + IMPULSE_LENGTH];
            let w2 = &self.padded[base + 2 * f..base + 2 * f + IMPULSE_LENGTH];
            let w3 = &self.padded[base + 3 * f..base + 3 * f + IMPULSE_LENGTH];
            for i in 0..IMPULSE_LENGTH {
                s0 = c[i].mul_add(w0[i], s0);
                s1 = c[i].mul_add(w1[i], s1);
                s2 = c[i].mul_add(w2[i], s2);
                s3 = c[i].mul_add(w3[i], s3);
            }
            out.extend([s0, s1, s2, s3]);
            self.next_out += 4 * f;
        }
        while self.next_out < end {
            let base = self.next_out - self.offset;
            let window = &self.padded[base..base + IMPULSE_LENGTH];
            let sum = c
                .iter()
                .zip(window)
                .fold(0.0_f64, |sum, (c, x)| c.mul_add(*x, sum));
            out.push(sum);
            self.next_out += f;
        }
        // Keep only what later outputs read.
        let consumed = self.next_out - self.offset;
        if consumed > 0 && consumed <= self.padded.len() {
            self.padded.drain(..consumed);
            self.offset = self.next_out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Upstream filters the trimmed track in place, then keeps every
    /// `factor`th sample. A direct transcription to compare against.
    fn reference(input: &[f32], filter: &LowPassFilter, factor: usize) -> Vec<f64> {
        let trimmed = input.len() - input.len() % factor;
        let x = |j: isize| {
            if j < 0 || j as usize >= trimmed {
                0.0
            } else {
                f64::from(input[j as usize]) / filter.gain
            }
        };
        (0..trimmed)
            .step_by(factor)
            .map(|n| {
                (0..IMPULSE_LENGTH).fold(0.0, |sum: f64, i| {
                    filter.coefficients[i].mul_add(x(n as isize - DELAY as isize + i as isize), sum)
                })
            })
            .collect()
    }

    #[test]
    fn streaming_matches_filtering_the_whole_track() {
        let input: Vec<f32> = (0..20_007)
            .map(|i| ((i as f32 * 0.37).sin() + (i as f32 * 0.011).cos()) * 0.4)
            .collect();
        let expected = reference(&input, &LowPassFilter::new(44_100, 2_000.0), 10);
        for chunk in [1, 7, 64, 4096, 20_007] {
            let mut downsampler = Downsampler::new(44_100, 2_000.0, 10);
            let mut out = Vec::new();
            for block in input.chunks(chunk) {
                downsampler.push(block, &mut out);
            }
            downsampler.finish(&mut out);
            assert_eq!(out, expected, "blocks of {chunk}");
        }
    }

    #[test]
    fn tracks_shorter_than_the_filter_still_finish() {
        for len in [0, 3, 9, 10, 95, 170] {
            let input = vec![0.5_f32; len];
            let mut downsampler = Downsampler::new(44_100, 2_000.0, 10);
            let mut out = Vec::new();
            downsampler.push(&input, &mut out);
            downsampler.finish(&mut out);
            assert_eq!(out.len(), len / 10, "length {len}");
        }
    }

    #[test]
    fn passes_the_band_and_stops_above_the_corner() {
        let filter = LowPassFilter::new(44_100, 2_000.0);
        let response = |hz: f64| {
            let (re, im) =
                filter
                    .coefficients
                    .iter()
                    .enumerate()
                    .fold((0.0, 0.0), |(re, im), (i, c)| {
                        let phase = -2.0 * std::f64::consts::PI * hz * i as f64 / 44_100.0;
                        (re + c * phase.cos(), im + c * phase.sin())
                    });
            f64::hypot(re, im) / filter.gain
        };
        assert!((response(440.0) - 1.0).abs() < 0.01, "{}", response(440.0));
        assert!(response(4_000.0) < 0.01, "{}", response(4_000.0));
    }
}
