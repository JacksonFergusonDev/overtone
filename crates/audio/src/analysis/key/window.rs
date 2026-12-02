// Ported from LibKeyFinder 2.2.8, src/windowfunctions.cpp and
// src/temporalwindowfactory.cpp (https://github.com/mixxxdj/libkeyfinder).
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

//! Window functions. The fused multiply-adds match what clang emits for
//! upstream's expressions on Apple Silicon.

use std::f64::consts::PI;

/// Blackman window value `n` of `width`.
pub(super) fn blackman(n: usize, width: usize) -> f64 {
    let n = n as f64;
    let last = (width - 1) as f64;
    let first = ((2.0 * PI * n) / last).cos().mul_add(-0.5, 0.42);
    ((4.0 * PI * n) / last).cos().mul_add(0.08, first)
}

/// Hamming window value `n` of `width`.
pub(super) fn hamming(n: usize, width: usize) -> f64 {
    let n = n as f64;
    let last = (width - 1) as f64;
    ((2.0 * PI * n) / last).cos().mul_add(-0.46, 0.54)
}

/// The Blackman window `SpectrumAnalyser` applies to each FFT frame.
pub(super) fn temporal_window(width: usize) -> Vec<f64> {
    (0..width).map(|n| blackman(n, width)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_symmetrical_and_range_from_0_to_1() {
        for width in [24, 25] {
            for window in [blackman, hamming] {
                assert!(window(0, width).abs() < 0.1);
                assert!((window(width / 2, width) - 1.0).abs() < 0.1);
                assert!(window(width - 1, width).abs() < 0.1);
                for n in 0..width / 2 {
                    let (a, b) = (window(n, width), window(width - 1 - n, width));
                    assert!((a - b).abs() < 1e-12, "{n}: {a} {b}");
                }
            }
        }
    }
}
