//! Low-band (`< 150 Hz`) transient cross-correlation micro-alignment.
//!
//! Neural and DSP beat trackers typically land 10 to 25 ms off the physical kick
//! transient, producing audible kick flamming when two drops are summed. After
//! snapping both decks' drops to their downbeats and time-stretching Deck B,
//! [`micro_align_offset_ms`] computes `< 150 Hz` kick-onset envelopes over the
//! first 4 to 8 bars after the drop and cross-correlates them across `±35 ms`.
//!
//! Sign convention: returns `nudge_ms` for Deck B such that reading Deck B at
//! `t_b = t_timeline - nudge_ms` aligns Deck B's kick attacks onto Deck A's.

use std::f64::consts::PI;

/// Maximum automatic transient search window (`±35 ms`).
pub const MAX_MICRO_ALIGN_MS: f32 = 35.0;
/// Low-pass cutoff isolating kick fundamentals and punch (`150 Hz`).
const KICK_LOWPASS_HZ: f64 = 150.0;
/// Envelope hop target (~0.5 ms per step, e.g. 24 frames at 48 kHz).
const TARGET_HOP_SEC: f64 = 0.000_5;

/// Computes a half-wave rectified `< 150 Hz` energy-onset envelope from an
/// interleaved stereo drop slice.
fn low_band_onset_envelope(interleaved: &[f32], sample_rate: u32, hop: usize) -> Vec<f64> {
    let frames = interleaved.len() / 2;
    if frames < hop * 4 {
        return Vec::new();
    }
    let sr = f64::from(sample_rate.max(8_000));
    // 2nd-order Butterworth low-pass at 150 Hz on mono sum.
    let k = (PI * (KICK_LOWPASS_HZ / sr).clamp(1e-4, 0.45)).tan();
    let k2 = k * k;
    let sqrt2_k = std::f64::consts::SQRT_2 * k;
    let norm = 1.0 / (1.0 + sqrt2_k + k2);
    let b0 = k2 * norm;
    let b1 = 2.0 * b0;
    let b2 = b0;
    let a1 = 2.0 * (k2 - 1.0) * norm;
    let a2 = (1.0 - sqrt2_k + k2) * norm;

    let (mut z1, mut z2) = (0.0_f64, 0.0_f64);
    let steps = frames / hop;
    let mut energies = Vec::with_capacity(steps);

    for step in 0..steps {
        let base = step * hop;
        let mut sum_sq = 0.0_f64;
        for i in 0..hop {
            let idx = (base + i) * 2;
            let mono = f64::midpoint(f64::from(interleaved[idx]), f64::from(interleaved[idx + 1]));
            let y = b0 * mono + z1;
            z1 = b1 * mono - a1 * y + z2;
            z2 = b2 * mono - a2 * y;
            sum_sq += y * y;
        }
        energies.push((sum_sq / hop as f64).sqrt());
    }

    // Half-wave rectified first difference highlights kick attacks rather than long sub tails.
    let mut onset = Vec::with_capacity(energies.len());
    onset.push(0.0);
    for w in energies.windows(2) {
        onset.push((w[1] - w[0]).max(0.0));
    }
    onset
}

/// Finds the millisecond nudge to apply to Deck B (within `±35 ms`) so its
/// `< 150 Hz` kick transients align with Deck A's over `drop_a` and `drop_b`.
pub fn micro_align_offset_ms(drop_a: &[f32], drop_b: &[f32], sample_rate: u32) -> f32 {
    let sr = sample_rate.max(8_000);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let hop = ((f64::from(sr) * TARGET_HOP_SEC).round() as usize).max(1);
    let env_a = low_band_onset_envelope(drop_a, sr, hop);
    let env_b = low_band_onset_envelope(drop_b, sr, hop);
    let len = env_a.len().min(env_b.len());
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let max_lag =
        ((f64::from(MAX_MICRO_ALIGN_MS) / 1000.0 * f64::from(sr)) / hop as f64).round() as isize;
    if len <= (max_lag.unsigned_abs() * 3).max(16) {
        return 0.0;
    }

    let norm_a: f64 = env_a[..len].iter().map(|x| x * x).sum::<f64>().sqrt();
    let norm_b: f64 = env_b[..len].iter().map(|x| x * x).sum::<f64>().sqrt();
    if norm_a < 1e-7 || norm_b < 1e-7 {
        return 0.0;
    }

    // `lag > 0` means `env_b[i + lag]` aligns with `env_a[i]` (Deck B's kicks are `lag` steps late).
    let mut scores = Vec::with_capacity((max_lag * 2 + 1).unsigned_abs());
    let mut best_idx = 0_usize;
    let mut best_score = f64::NEG_INFINITY;

    for (idx, lag) in (-max_lag..=max_lag).enumerate() {
        let (start_a, start_b, count) = if lag >= 0 {
            let l = lag.unsigned_abs();
            (0, l, len - l)
        } else {
            let l = lag.unsigned_abs();
            (l, 0, len - l)
        };
        let mut dot = 0.0_f64;
        for i in 0..count {
            dot += env_a[start_a + i] * env_b[start_b + i];
        }
        // Slight 2% tie-breaker preference toward 0 ms when two peaks are identical.
        let penalty = 1.0 - 0.02 * (lag.abs() as f64 / max_lag.max(1) as f64);
        let score = (dot / (norm_a * norm_b)) * penalty;
        scores.push((lag, score));
        if score > best_score {
            best_score = score;
            best_idx = idx;
        }
    }

    // Require a meaningful correlation peak before shifting away from the downbeat grid.
    if best_score < 0.08 {
        return 0.0;
    }

    let mut refined_lag = scores[best_idx].0 as f64;
    if best_idx > 0 && best_idx + 1 < scores.len() {
        let y0 = scores[best_idx - 1].1;
        let y1 = scores[best_idx].1;
        let y2 = scores[best_idx + 1].1;
        let denom = y0 - 2.0 * y1 + y2;
        if denom.abs() > 1e-9 {
            let delta = 0.5 * (y0 - y2) / denom;
            refined_lag += delta.clamp(-0.5, 0.5);
        }
    }

    let step_ms = (hop as f64 * 1000.0) / f64::from(sr);
    // Positive lag = Deck B's kicks occur later in its buffer -> negative nudge advances Deck B.
    #[allow(clippy::cast_possible_truncation)]
    let nudge_ms = (-refined_lag * step_ms) as f32;
    let clamped = nudge_ms.clamp(-MAX_MICRO_ALIGN_MS, MAX_MICRO_ALIGN_MS);
    if clamped.abs() < 0.05 {
        0.0
    } else {
        (clamped * 10.0).round() / 10.0
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    fn kick_train(sr: u32, seconds: usize, offset_ms: f64) -> Vec<f32> {
        let frames = sr as usize * seconds;
        let mut buf = vec![0.0_f32; frames * 2];
        let beat_frames = (60.0 / 128.0 * f64::from(sr)).round() as isize;
        let offset_frames = (offset_ms / 1000.0 * f64::from(sr)).round() as isize;
        let mut b = (0.25 * f64::from(sr)) as isize + offset_frames;
        while b + 3000 < frames.cast_signed() {
            if b >= 0 {
                let start = b.unsigned_abs();
                for k in 0..3000 {
                    let dt = k as f64 / f64::from(sr);
                    let env = (-dt * 22.0).exp();
                    let phase = TAU * (54.0 * dt + (95.0 / 45.0) * (1.0 - (-45.0 * dt).exp()));
                    #[allow(clippy::cast_possible_truncation)]
                    let sample = (0.7 * env * phase.sin()) as f32;
                    buf[(start + k) * 2] += sample;
                    buf[(start + k) * 2 + 1] += sample;
                }
            }
            b += beat_frames;
        }
        buf
    }

    #[test]
    fn recovers_positive_and_negative_kick_offsets_with_correct_sign() {
        let sr = 48_000;
        let deck_a = kick_train(sr, 6, 0.0);

        // Deck B's kicks are 18.5 ms LATE -> nudge_ms must be ~ -18.5 ms (advance Deck B).
        let deck_b_late = kick_train(sr, 6, 18.5);
        let nudge_late = micro_align_offset_ms(&deck_a, &deck_b_late, sr);
        assert!(
            (nudge_late - (-18.5)).abs() <= 1.0,
            "expected ~ -18.5 ms, got {nudge_late} ms"
        );

        // Deck B's kicks are 21.0 ms EARLY -> nudge_ms must be ~ +21.0 ms (delay Deck B).
        let deck_b_early = kick_train(sr, 6, -21.0);
        let nudge_early = micro_align_offset_ms(&deck_a, &deck_b_early, sr);
        assert!(
            (nudge_early - 21.0).abs() <= 1.0,
            "expected ~ +21.0 ms, got {nudge_early} ms"
        );

        // Already aligned -> ~0.0 ms.
        let nudge_zero = micro_align_offset_ms(&deck_a, &deck_a, sr);
        assert!(
            nudge_zero.abs() <= 0.5,
            "expected ~0 ms, got {nudge_zero} ms"
        );
    }

    #[test]
    fn silence_returns_zero_offset() {
        let silent = vec![0.0_f32; 48_000 * 4];
        assert_eq!(micro_align_offset_ms(&silent, &silent, 48_000), 0.0);
    }
}
