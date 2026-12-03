// Ported from LibKeyFinder 2.2.8, src/keyfinder.cpp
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
// THIRD-PARTY-NOTICES.md.

//! Musical key detection: a Rust port of LibKeyFinder 2.2.8.
//!
//! The pipeline is upstream's, file for file:
//!
//! 1. Low-pass filter the mono mix just above the top analysed note (B6,
//!    1,975.5 Hz) and keep every `factor`th sample, bringing 44.1 kHz down
//!    to 4,410 Hz ([`lowpass`], `KeyFinder::preprocess`).
//! 2. Blackman-window frames of 16,384 samples every 4,096, FFT them, and
//!    map the magnitudes onto 72 semitone bands from C1 to B6 with a kernel
//!    that approximates a constant-Q transform ([`chroma`]).
//! 3. Average the bands over the whole track and pick the major or minor
//!    tone profile, at each of the twelve rotations, with the highest
//!    cosine similarity ([`classifier`]).
//!
//! [`KeyAnalyzer`] streams: it takes blocks as the analysis pass decodes
//! them and gives the same key as upstream's `keyOfAudio` on the whole
//! track. The differences from upstream are realfft in place of FFTW, and
//! that the low-pass filter computes only the samples the decimation keeps
//! (upstream's "shortcut", which it also takes). Sums use fused
//! multiply-adds where clang emits them for upstream's code, so most
//! values match the C++ library to the last bit or close to it. See
//! `engineering/decisions/key-and-bpm.md` for the agreement measured
//! against the C++ library.

mod chroma;
mod classifier;
mod constants;
mod lowpass;
mod window;

use overtone_model::MusicalKey;

use chroma::SpectrumAnalyser;
use constants::last_frequency;
use lowpass::Downsampler;

/// Name stored with each analyzed key.
pub const KEY_ALGORITHM: &str = "libkeyfinder";
/// Version of the port. Bump it when results change, so stored keys from
/// older versions are re-analyzed. Version 1 matches LibKeyFinder 2.2.8.
pub const KEY_ALGORITHM_VERSION: u32 = 1;

/// Streams mono audio and estimates its key.
pub struct KeyAnalyzer {
    downsampler: Downsampler,
    analyser: SpectrumAnalyser,
    downsampled: Vec<f64>,
}

impl KeyAnalyzer {
    /// An analyzer for mono audio at `sample_rate`, or `None` when the rate
    /// is too low to hold the top analysed note (below about 4.35 kHz).
    pub fn new(sample_rate: u32) -> Option<Self> {
        // Upstream's filter frequencies "approximate original experiment
        // values".
        let lpf_cutoff = last_frequency() * 1.012;
        let ds_cutoff = last_frequency() * 1.10;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small positive ratio"
        )]
        let factor = (f64::from(sample_rate / 2) / ds_cutoff).floor() as u32;
        if factor == 0 {
            return None;
        }
        // Integer division, as upstream's `AudioData::downsample` does.
        let frame_rate = sample_rate / factor;
        Some(Self {
            downsampler: Downsampler::new(sample_rate, lpf_cutoff, factor as usize),
            analyser: SpectrumAnalyser::new(frame_rate),
            downsampled: Vec::new(),
        })
    }

    /// Adds the next block of mono samples.
    pub fn push(&mut self, mono: &[f32]) {
        self.downsampled.clear();
        self.downsampler.push(mono, &mut self.downsampled);
        self.analyser.push(&self.downsampled);
    }

    /// The key of everything pushed, or `None` for silence.
    pub fn finish(self) -> Option<MusicalKey> {
        key_of_chroma(&self.chroma())
    }

    /// The track's average chroma vector: [`CHROMA_BANDS`] semitones from
    /// C1 to B6.
    pub fn chroma(mut self) -> [f64; CHROMA_BANDS] {
        self.downsampled.clear();
        self.downsampler.finish(&mut self.downsampled);
        self.analyser.push(&self.downsampled);
        self.analyser.finish()
    }
}

/// Semitone bands in a chroma vector: six octaves from C1.
pub const CHROMA_BANDS: usize = constants::BANDS;

/// The key a chroma vector matches best, or `None` for silence.
pub fn key_of_chroma(chroma: &[f64; CHROMA_BANDS]) -> Option<MusicalKey> {
    classifier::classify(chroma).map(key_from_index)
}

/// Each key's similarity to a chroma vector, best first. For diagnosing
/// near ties; [`key_of_chroma`] breaks exact ties as upstream does.
pub fn key_scores(chroma: &[f64; CHROMA_BANDS]) -> Vec<(MusicalKey, f64)> {
    let mut scores: Vec<_> = classifier::scores(chroma)
        .into_iter()
        .enumerate()
        .map(|(index, score)| (key_from_index(index), score))
        .collect();
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    scores
}

/// Upstream's `key_t`: `2 * s` is the major key `s` semitones above A,
/// `2 * s + 1` the minor one.
fn key_from_index(index: usize) -> MusicalKey {
    let semitones_above_a = u8::try_from(index / 2).unwrap_or(0);
    MusicalKey::new(9 + semitones_above_a, index % 2 == 1)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    fn sine(i: usize, hz: f64, rate: u32) -> f32 {
        #[allow(clippy::cast_possible_truncation, reason = "a test signal")]
        let s = (2.0 * PI * hz * i as f64 / f64::from(rate)).sin() as f32;
        s
    }

    fn key_of(samples: &[f32], rate: u32, block: usize) -> Option<MusicalKey> {
        let mut analyzer = KeyAnalyzer::new(rate).expect("supported rate");
        for chunk in samples.chunks(block) {
            analyzer.push(chunk);
        }
        analyzer.finish()
    }

    /// Upstream's `KeyFinderTest.BasicUseCase`: one second of an A minor
    /// triad.
    #[test]
    fn a_minor_triad_is_a_minor() {
        let rate = 44_100;
        let samples: Vec<f32> = (0..rate as usize)
            .map(|i| sine(i, 440.0, rate) + sine(i, 523.2511, rate) + sine(i, 659.2551, rate))
            .collect();
        assert_eq!(key_of(&samples, rate, 4096), MusicalKey::parse("Am"));
    }

    /// Chroma values from the C++ library (Homebrew LibKeyFinder 2.2.8)
    /// for the triad above, on the same f32 samples. The port matches to
    /// within a few units in the last place.
    #[test]
    fn chroma_matches_the_cpp_library() {
        let rate = 44_100;
        let samples: Vec<f32> = (0..rate as usize)
            .map(|i| sine(i, 440.0, rate) + sine(i, 523.2511, rate) + sine(i, 659.2551, rate))
            .collect();
        let mut analyzer = KeyAnalyzer::new(rate).expect("supported rate");
        analyzer.push(&samples);
        let chroma = analyzer.chroma();
        for (band, expected) in CPP_TRIAD_CHROMA {
            let got = chroma[band];
            assert!(
                (got - expected).abs() <= expected.abs() * 1e-12,
                "band {band}: {got} against {expected}"
            );
        }
    }

    /// Bands of the C++ library's collapsed chroma for the triad (C1, A1,
    /// A2, A3, A4, C5, E5, C6, B6).
    const CPP_TRIAD_CHROMA: [(usize, f64); 9] = [
        (0, 1.577_316_411_927_921e1),
        (9, 2.679_143_083_243_913e1),
        (21, 5.615_491_452_471_588e1),
        (33, 1.379_322_156_235_67e2),
        (45, 1.842_442_245_070_658_5e4),
        (48, 1.941_713_328_079_579_5e4),
        (52, 2.071_294_896_352_970_7e4),
        (60, 4.131_672_308_195_396_7e2),
        (71, 4.456_648_798_246_225e2),
    ];

    /// A I-V-vi-IV progression in E flat major, as piano-like tones with
    /// harmonics, should come out E flat major, at any block size and at
    /// 44.1 and 48 kHz.
    #[test]
    fn chord_progression_in_e_flat_major() {
        // MIDI notes: Eb major, Bb major, C minor, Ab major, with the bass
        // an octave down.
        let chords: [[u8; 4]; 4] = [
            [51, 63, 67, 70],
            [46, 62, 65, 70],
            [48, 63, 67, 72],
            [44, 63, 68, 72],
        ];
        for rate in [44_100, 48_000] {
            let chord_len = rate as usize; // one second per chord
            let mut samples = Vec::with_capacity(chord_len * 8);
            for bar in 0..8 {
                let chord = chords[bar % 4];
                for i in 0..chord_len {
                    let decay = (-3.0 * i as f64 / chord_len as f64).exp();
                    let mut s = 0.0;
                    for &note in &chord {
                        let hz = 440.0 * 2_f64.powf((f64::from(note) - 69.0) / 12.0);
                        for (h, amp) in [(1.0, 1.0), (2.0, 0.5), (3.0, 0.25)] {
                            s += amp * (2.0 * PI * hz * h * i as f64 / f64::from(rate)).sin();
                        }
                    }
                    #[allow(clippy::cast_possible_truncation, reason = "a test signal")]
                    samples.push((s * decay * 0.1) as f32);
                }
            }
            for block in [1024, 4096, 100_000] {
                assert_eq!(
                    key_of(&samples, rate, block),
                    MusicalKey::parse("Eb"),
                    "{rate} Hz, blocks of {block}"
                );
            }
        }
    }

    #[test]
    fn silence_and_tiny_inputs_have_no_key() {
        assert_eq!(key_of(&vec![0.0; 100_000], 44_100, 4096), None);
        assert_eq!(key_of(&[], 44_100, 4096), None);
        assert_eq!(key_of(&[0.5; 7], 44_100, 4096), None);
    }

    #[test]
    fn rates_too_low_for_the_top_note_are_refused() {
        assert!(KeyAnalyzer::new(4_000).is_none());
        assert!(KeyAnalyzer::new(8_000).is_some());
        assert!(KeyAnalyzer::new(192_000).is_some());
    }

    #[test]
    fn key_indices_map_to_upstream_names() {
        let names = [
            "A", "Am", "Bb", "Bbm", "B", "Bm", "C", "Cm", "Db", "C#m", "D", "Dm", "Eb", "Ebm", "E",
            "Em", "F", "Fm", "F#", "F#m", "G", "Gm", "Ab", "Abm",
        ];
        for (index, name) in names.iter().enumerate() {
            assert_eq!(
                Some(key_from_index(index)),
                MusicalKey::parse(name),
                "{name}"
            );
        }
    }
}
