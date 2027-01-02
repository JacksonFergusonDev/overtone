//! Band-limited reading of a deck buffer at any platter speed, forward or backward.

use std::sync::LazyLock;

/// Zero crossings of the sinc kernel on each side of the read position.
const ZERO_CROSSINGS: usize = 4;
const STEPS_PER_CROSSING: usize = 512;
const TABLE_LEN: usize = ZERO_CROSSINGS * STEPS_PER_CROSSING + 2;
/// Fastest read the kernel widens for, which bounds the work per sample to 64 taps.
const MAX_STEP: f64 = 8.0;

/// Hann-windowed sinc from its center to its last zero crossing.
static KERNEL: LazyLock<[f32; TABLE_LEN]> = LazyLock::new(|| {
    let mut table = [0.0_f32; TABLE_LEN];
    for (i, slot) in table.iter_mut().enumerate() {
        let x = i as f64 / STEPS_PER_CROSSING as f64;
        let radians = std::f64::consts::PI * x;
        let sinc = if i == 0 { 1.0 } else { radians.sin() / radians };
        let window = 0.5 + 0.5 * (radians / ZERO_CROSSINGS as f64).cos();
        if x < ZERO_CROSSINGS as f64 {
            #[allow(clippy::cast_possible_truncation)]
            {
                *slot = (sinc * window) as f32;
            }
        }
    }
    table
});

/// Builds the kernel table ahead of time, so the audio thread never does.
pub(super) fn prepare() {
    LazyLock::force(&KERNEL);
}

/// Reads interleaved stereo `samples` at frame `pos`, moving `step` frames per output frame.
///
/// The kernel widens above one frame per frame, which filters out what would alias. Frames
/// outside the buffer are silence.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn read(samples: &[f32], pos: f64, step: f64) -> (f32, f32) {
    let cutoff = 1.0 / step.abs().clamp(1.0, MAX_STEP);
    let half = ZERO_CROSSINGS as f64 / cutoff;
    let frames = (samples.len() / 2).cast_signed();
    let first = (pos - half).ceil() as isize;
    let last = (pos + half).floor() as isize;
    if last < 0 || first >= frames {
        return (0.0, 0.0);
    }
    let table = &*KERNEL;
    let scale = cutoff * STEPS_PER_CROSSING as f64;
    let (mut left, mut right, mut total) = (0.0_f32, 0.0_f32, 0.0_f32);
    for n in first..=last {
        let at = (n as f64 - pos).abs() * scale;
        let i = (at as usize).min(TABLE_LEN - 2);
        let weight = table[i] + (at - i as f64) as f32 * (table[i + 1] - table[i]);
        total += weight;
        if n >= 0 && n < frames {
            let base = n as usize * 2;
            left += weight * samples[base];
            right += weight * samples[base + 1];
        }
    }
    if total.abs() < 1e-6 {
        (0.0, 0.0)
    } else {
        (left / total, right / total)
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    fn tone(hz: f64, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|n| {
                #[allow(clippy::cast_possible_truncation)]
                let s = (TAU * hz * n as f64 / 48_000.0).sin() as f32;
                [s, s]
            })
            .collect()
    }

    fn peak_reading(samples: &[f32], step: f64) -> f32 {
        let start = if step < 0.0 { 3_900.0 } else { 100.0 };
        (0..500)
            .map(|i| read(samples, start + f64::from(i) * step, step).0.abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn whole_frames_come_back_unchanged_at_normal_speed() {
        let samples = tone(1_000.0, 64);
        for frame in 8..40 {
            let (left, _) = read(&samples, frame as f64, 1.0);
            assert!((left - samples[frame * 2]).abs() < 1e-6);
        }
    }

    #[test]
    fn fast_reads_keep_low_tones_and_remove_ones_that_would_alias() {
        // At 4x only tones under 6 kHz fit below the 24 kHz limit.
        assert!(peak_reading(&tone(500.0, 4_000), 4.0) > 0.95);
        assert!(peak_reading(&tone(15_000.0, 4_000), 4.0) < 0.05);
        assert!(peak_reading(&tone(15_000.0, 4_000), -4.0) < 0.05);
    }

    #[test]
    fn frames_outside_the_buffer_are_silence() {
        let samples = tone(1_000.0, 64);
        assert_eq!(read(&samples, -40.0, 4.0), (0.0, 0.0));
        assert_eq!(read(&samples, 200.0, 4.0), (0.0, 0.0));
    }
}
