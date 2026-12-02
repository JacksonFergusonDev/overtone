// Ported from LibKeyFinder 2.2.8, src/keyclassifier.cpp and
// src/toneprofiles.cpp (https://github.com/mixxxdj/libkeyfinder).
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

//! Picks the key whose tone profile is most similar to the chroma vector.

use super::constants::{BANDS, OCTAVES, SEMITONES, tone_profile_major, tone_profile_minor};

/// A tone profile, compared at each of the twelve rotations. Upstream keeps
/// each octave as a ring of linked nodes; indexing modulo 12 walks the same
/// ring.
pub(super) struct ToneProfile {
    profile: [f64; BANDS],
}

impl ToneProfile {
    pub(super) fn new(profile: &[f64; BANDS]) -> Self {
        Self { profile: *profile }
    }

    /// Cosine similarity with the profile's tonic `offset` semitones above
    /// A. Chroma bands start at C, three semitones above A.
    pub(super) fn cosine_similarity(&self, input: &[f64; BANDS], offset: usize) -> f64 {
        let mut intersection = 0.0_f64;
        let mut profile_norm = 0.0;
        let mut input_norm = 0.0;
        for o in 0..OCTAVES {
            let octave = &self.profile[o * SEMITONES..(o + 1) * SEMITONES];
            for i in 0..SEMITONES {
                let p = octave[(i + 3 + SEMITONES - offset) % SEMITONES];
                let x = input[o * SEMITONES + i];
                intersection = x.mul_add(p, intersection);
                profile_norm += p * p;
                input_norm += x * x;
            }
        }
        if profile_norm > 0.0 && input_norm > 0.0 {
            intersection / (profile_norm.sqrt() * input_norm.sqrt())
        } else {
            0.0
        }
    }
}

/// Classifies a chroma vector as one of upstream's 24 keys, or `None` for
/// silence: index `2 * s` is the major key `s` semitones above A, `2 * s +
/// 1` the minor.
pub(super) fn classify(chroma: &[f64; BANDS]) -> Option<usize> {
    let scores = scores(chroma);
    // The silence profile is all zeros, so its similarity is always 0.
    let mut best_score = 0.0;
    let mut best = None;
    for (i, &score) in scores.iter().enumerate() {
        if score > best_score {
            best_score = score;
            best = Some(i);
        }
    }
    best
}

/// Similarity of each of upstream's 24 keys, in its order.
pub(super) fn scores(chroma: &[f64; BANDS]) -> [f64; 24] {
    let major = ToneProfile::new(&tone_profile_major());
    let minor = ToneProfile::new(&tone_profile_minor());
    let mut scores = [0.0; 24];
    for i in 0..SEMITONES {
        scores[i * 2] = major.cosine_similarity(chroma, i);
        scores[i * 2 + 1] = minor.cosine_similarity(chroma, i);
    }
    scores
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chroma_of(pitch_classes: &[usize]) -> [f64; BANDS] {
        let mut chroma = [0.0; BANDS];
        for o in 0..OCTAVES {
            for &pc in pitch_classes {
                chroma[o * SEMITONES + pc] = 1.0;
            }
        }
        chroma
    }

    #[test]
    fn silence_has_no_key() {
        assert_eq!(classify(&[0.0; BANDS]), None);
    }

    #[test]
    fn triads_give_their_keys() {
        // Pitch classes from C. Upstream key 1 is A minor, 6 C major, 7 C
        // minor, 20 G major.
        assert_eq!(classify(&chroma_of(&[9, 0, 4])), Some(1));
        assert_eq!(classify(&chroma_of(&[0, 4, 7])), Some(6));
        assert_eq!(classify(&chroma_of(&[0, 3, 7])), Some(7));
        assert_eq!(classify(&chroma_of(&[7, 11, 2])), Some(20));
    }

    #[test]
    fn rotation_puts_the_tonic_weight_on_the_tonic() {
        let profile = ToneProfile::new(&tone_profile_major());
        // Only C sounds: the C major rotation (offset 3) should score it
        // with the tonic weight, the strongest in the profile.
        let only_c = chroma_of(&[0]);
        let best = (0..SEMITONES)
            .max_by(|&a, &b| {
                profile
                    .cosine_similarity(&only_c, a)
                    .total_cmp(&profile.cosine_similarity(&only_c, b))
            })
            .expect("twelve rotations");
        assert_eq!(best, 3);
    }
}
