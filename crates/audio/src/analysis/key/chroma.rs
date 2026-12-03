// Ported from LibKeyFinder 2.2.8, src/chromatransform.cpp,
// src/spectrumanalyser.cpp, src/chromagram.cpp, and src/fftadapter.cpp
// (https://github.com/mixxxdj/libkeyfinder).
//
//   Copyright 2011-2015 Ibrahim Sha'ath
//
//   LibKeyFinder is free software: you can redistribute it and/or modify
//   it under the terms of the GNU General Public License as published by
//   the Free Software Foundation, either version 3 of the License, or
//   (at your option) any later version.
//
// Rust port for Overtone, distributed under GPL-3.0-only. See
// THIRD-PARTY-NOTICES.md. FFTW is replaced by realfft.

//! The chromagram: a 72-band (six octave) spectrum per FFT frame, averaged
//! over the track.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "FFT bin offsets are small and non-negative"
)]

use std::f64::consts::PI;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use super::constants::{
    BANDS, DIRECT_SK_STRETCH, FFT_FRAME_SIZE, HOP_SIZE, SEMITONES, frequency_of_band,
};
use super::window::temporal_window;

/// Maps an FFT magnitude spectrum onto the chroma bands with a kernel per
/// band that approximates a constant-Q transform.
pub(super) struct ChromaTransform {
    band_offsets: Vec<usize>,
    kernel: Vec<Vec<f64>>,
}

impl ChromaTransform {
    pub(super) fn new(frame_rate: u32) -> Self {
        let rate = f64::from(frame_rate);
        let q_factor = DIRECT_SK_STRETCH * (2_f64.powf(1.0 / SEMITONES as f64) - 1.0);
        let mut band_offsets = Vec::with_capacity(BANDS);
        let mut kernel = Vec::with_capacity(BANDS);
        for band in 0..BANDS {
            let frequency = frequency_of_band(band);
            let centre = frequency * FFT_FRAME_SIZE as f64 / rate;
            let width = centre * q_factor;
            let beginning = centre - (width / 2.0);
            let end = beginning + width;
            let offset = beginning.ceil() as usize;
            let mut coefficients = Vec::new();
            let mut sum = 0.0;
            for bin in offset..=end.floor() as usize {
                let coefficient = kernel_window(bin as f64 - beginning, width);
                sum += coefficient;
                coefficients.push(coefficient);
            }
            // Normalised by the sum of coefficients and the band's
            // frequency, which models a CQT very closely.
            for coefficient in &mut coefficients {
                *coefficient = *coefficient / sum * frequency;
            }
            band_offsets.push(offset);
            kernel.push(coefficients);
        }
        Self {
            band_offsets,
            kernel,
        }
    }

    /// Chroma vector of one frame's FFT magnitudes.
    fn chroma_vector(&self, magnitudes: &[f64]) -> [f64; BANDS] {
        let mut chroma = [0.0; BANDS];
        for (band, value) in chroma.iter_mut().enumerate() {
            let offset = self.band_offsets[band];
            *value = self.kernel[band]
                .iter()
                .zip(&magnitudes[offset..])
                .fold(0.0, |sum: f64, (k, m)| m.mul_add(*k, sum));
        }
        chroma
    }

    /// Highest FFT bin any band reads.
    fn last_bin(&self) -> usize {
        self.band_offsets[BANDS - 1] + self.kernel[BANDS - 1].len()
    }
}

/// Upstream's "discretely sampled continuous function, but different to
/// other window functions".
fn kernel_window(n: f64, width: f64) -> f64 {
    1.0 - ((2.0 * PI * n) / width).cos()
}

/// Turns downsampled audio into chroma vectors, one per hop of
/// [`HOP_SIZE`] over frames of [`FFT_FRAME_SIZE`], and averages them.
pub(super) struct SpectrumAnalyser {
    transform: ChromaTransform,
    window: Vec<f64>,
    fft: Arc<dyn RealToComplex<f64>>,
    frame: Vec<f64>,
    spectrum: Vec<Complex<f64>>,
    scratch: Vec<Complex<f64>>,
    magnitudes: Vec<f64>,
    /// Downsampled audio not yet consumed by a whole frame.
    buffer: Vec<f64>,
    /// One chroma vector per hop, kept until the track ends because the
    /// average divides each by the final hop count.
    hops: Vec<[f64; BANDS]>,
}

impl SpectrumAnalyser {
    pub(super) fn new(frame_rate: u32) -> Self {
        let fft = RealFftPlanner::<f64>::new().plan_fft_forward(FFT_FRAME_SIZE);
        let transform = ChromaTransform::new(frame_rate);
        let magnitudes = vec![0.0; transform.last_bin()];
        Self {
            frame: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window: temporal_window(FFT_FRAME_SIZE),
            transform,
            magnitudes,
            buffer: Vec::new(),
            hops: Vec::new(),
        }
    }

    /// Adds downsampled audio and analyses every whole frame it completes
    /// (`SpectrumAnalyser::chromagramOfWholeFrames`).
    pub(super) fn push(&mut self, samples: &[f64]) {
        self.buffer.extend_from_slice(samples);
        let mut start = 0;
        while self.buffer.len() - start >= FFT_FRAME_SIZE {
            self.analyse_frame(start);
            start += HOP_SIZE;
        }
        self.buffer.drain(..start);
    }

    fn analyse_frame(&mut self, start: usize) {
        let samples = &self.buffer[start..start + FFT_FRAME_SIZE];
        for ((slot, sample), w) in self.frame.iter_mut().zip(samples).zip(&self.window) {
            *slot = sample * w;
        }
        self.fft
            .process_with_scratch(&mut self.frame, &mut self.spectrum, &mut self.scratch)
            .expect("buffer sizes match the plan");
        for (magnitude, bin) in self.magnitudes.iter_mut().zip(&self.spectrum) {
            *magnitude = (bin.re * bin.re + bin.im * bin.im).sqrt();
        }
        self.hops
            .push(self.transform.chroma_vector(&self.magnitudes));
    }

    /// Zero-pads what is left to whole hops, as `KeyFinder::finalChromagram`
    /// does, and averages every hop (`Chromagram::collapseToOneHop`).
    pub(super) fn finish(mut self) -> [f64; BANDS] {
        let remaining = self.buffer.len();
        if remaining > 0 {
            let padded_hops = remaining.div_ceil(HOP_SIZE);
            let final_length = FFT_FRAME_SIZE + (padded_hops - 1) * HOP_SIZE;
            self.push(&vec![0.0; final_length - remaining]);
        }
        let mut chroma = [0.0; BANDS];
        let count = self.hops.len() as f64;
        for hop in &self.hops {
            for (sum, value) in chroma.iter_mut().zip(hop) {
                *sum += value / count;
            }
        }
        chroma
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernels_rise_with_frequency_and_peak_on_their_band() {
        let transform = ChromaTransform::new(4410);
        for band in 1..BANDS {
            assert!(transform.band_offsets[band] > transform.band_offsets[band - 1]);
            assert!(transform.kernel[band].len() >= transform.kernel[band - 1].len());
        }
        for band in 0..BANDS {
            let kernel = &transform.kernel[band];
            let peak = kernel
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i)
                .expect("non-empty kernel");
            let peak_hz = (transform.band_offsets[band] + peak) as f64 * 4410.0 / 16384.0;
            let bin_hz = 4410.0 / 16384.0;
            assert!(
                (peak_hz - frequency_of_band(band)).abs() <= bin_hz,
                "band {band}: {peak_hz} Hz"
            );
        }
    }

    #[test]
    fn a_frame_is_counted_per_hop_and_the_tail_is_padded() {
        // 44,100 downsampled samples: 7 whole hops, then the remainder
        // padded to 4 more (upstream's ProgressiveUseCase arithmetic).
        let mut analyser = SpectrumAnalyser::new(4410);
        analyser.push(&vec![0.25; 44_100]);
        assert_eq!(analyser.hops.len(), 7);
        assert_eq!(analyser.buffer.len(), 44_100 - 7 * HOP_SIZE);
        let remaining = analyser.buffer.len();
        let padded_hops = remaining.div_ceil(HOP_SIZE);
        let final_length = FFT_FRAME_SIZE + (padded_hops - 1) * HOP_SIZE;
        analyser.push(&vec![0.0; final_length - remaining]);
        assert_eq!(analyser.hops.len(), 11);
        assert_eq!(analyser.buffer.len(), 12_288);
    }
}
