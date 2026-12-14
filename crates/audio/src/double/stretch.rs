//! Pitch-preserving and varispeed time-stretching behind [`TimeStretcher`].
//!
//! See `engineering/decisions/quick-double.md` for the Apple Silicon benchmark
//! comparing `signalsmith-stretch`, Rubber Band R2/R3, `timestretch`,
//! SoundTouch, `ffmpeg atempo`, and `rubato`.

use overtone_model::DoubleStretchMode;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, FixedAsync, Indexing, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

/// Ratios within `0.01%` of `1.0` pass audio through untouched.
pub const IDENTITY_TEMPO_TOLERANCE: f64 = 1e-4;

/// Minimum supported tempo ratio (`0.5x`, half speed).
pub const MIN_TEMPO_RATIO: f64 = 0.5;
/// Maximum supported tempo ratio (`2.0x`, double speed).
pub const MAX_TEMPO_RATIO: f64 = 2.0;

/// Stretches an interleaved stereo buffer at `sample_rate` by `tempo_ratio`
/// (`target_bpm / source_bpm`, so `1.04` plays 4% faster and produces
/// `round(input_frames / 1.04)` stereo frames).
pub trait TimeStretcher: Send + Sync {
    fn stretch_stereo(&self, interleaved: &[f32], sample_rate: u32, tempo_ratio: f64) -> Vec<f32>;
}

/// Pitch-preserving spectral time-stretcher backed by `signalsmith-stretch`
/// (`Stretch::preset_default` + `Stretch::exact`).
#[derive(Debug, Default, Clone, Copy)]
pub struct SignalsmithStretcher;

impl TimeStretcher for SignalsmithStretcher {
    fn stretch_stereo(&self, interleaved: &[f32], sample_rate: u32, tempo_ratio: f64) -> Vec<f32> {
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return Vec::new();
        }
        let ratio = tempo_ratio.clamp(MIN_TEMPO_RATIO, MAX_TEMPO_RATIO);
        if (ratio - 1.0).abs() < IDENTITY_TEMPO_TOLERANCE {
            return interleaved[..frames * 2].to_vec();
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let expected_frames = ((frames as f64) / ratio).round().max(1.0) as usize;
        let mut stretcher = signalsmith_stretch::Stretch::preset_default(2, sample_rate.max(8_000));
        let mut out = vec![0.0_f32; expected_frames * 2];
        stretcher.exact(&interleaved[..frames * 2], &mut out);
        out
    }
}

/// Linked pitch-and-tempo varispeed resampler backed by `rubato`'s cubic sinc filter.
#[derive(Debug, Default, Clone, Copy)]
pub struct RubatoVarispeedStretcher;

impl TimeStretcher for RubatoVarispeedStretcher {
    fn stretch_stereo(&self, interleaved: &[f32], _sample_rate: u32, tempo_ratio: f64) -> Vec<f32> {
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return Vec::new();
        }
        let ratio = tempo_ratio.clamp(MIN_TEMPO_RATIO, MAX_TEMPO_RATIO);
        if (ratio - 1.0).abs() < IDENTITY_TEMPO_TOLERANCE {
            return interleaved[..frames * 2].to_vec();
        }
        let duration_ratio = 1.0 / ratio;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let expected_frames = ((frames as f64) * duration_ratio).round().max(1.0) as usize;

        let params = SincInterpolationParameters {
            sinc_len: 256,
            f_cutoff: None,
            interpolation: SincInterpolationType::Cubic,
            oversampling_factor: 256,
            window: WindowFunction::BlackmanHarris2,
        };
        let chunk = 1024_usize;
        let Ok(mut resampler) =
            Async::<f32>::new_sinc(duration_ratio, 1.0, &params, chunk, 2, FixedAsync::Input)
        else {
            return interleaved[..frames * 2].to_vec();
        };

        let mut skip = resampler.output_delay();
        let mut out_buf = vec![0.0_f32; resampler.output_frames_max() * 2];
        let mut out = Vec::with_capacity(expected_frames * 2 + 2048);

        let mut pos = 0;
        while pos + chunk <= frames {
            let slice = &interleaved[pos * 2..(pos + chunk) * 2];
            let Ok(input) = InterleavedSlice::new(slice, 2, chunk) else {
                break;
            };
            let frames_out = resampler.output_frames_next();
            let Ok(mut output) = InterleavedSlice::new_mut(&mut out_buf, 2, frames_out) else {
                break;
            };
            let Ok((_, written)) = resampler.process_into_buffer(&input, &mut output, None) else {
                break;
            };
            let drop = skip.min(written);
            skip -= drop;
            out.extend_from_slice(&out_buf[drop * 2..written * 2]);
            pos += chunk;
        }

        let rem = frames - pos;
        let mut tail = vec![0.0_f32; chunk * 2];
        if rem > 0 {
            tail[..rem * 2].copy_from_slice(&interleaved[pos * 2..frames * 2]);
        }
        let mut partial = Some(rem);
        let mut guard = 0;
        while out.len() / 2 < expected_frames && guard < 48 {
            let Ok(input) = InterleavedSlice::new(&tail, 2, chunk) else {
                break;
            };
            let frames_out = resampler.output_frames_next();
            let Ok(mut output) = InterleavedSlice::new_mut(&mut out_buf, 2, frames_out) else {
                break;
            };
            let idx = Indexing {
                input_offset: 0,
                output_offset: 0,
                partial_len: partial,
                active_channels_mask: None,
            };
            let Ok((_, written)) = resampler.process_into_buffer(&input, &mut output, Some(&idx))
            else {
                break;
            };
            let drop = skip.min(written);
            skip -= drop;
            out.extend_from_slice(&out_buf[drop * 2..written * 2]);
            tail.fill(0.0);
            partial = Some(0);
            guard += 1;
        }

        out.resize(expected_frames * 2, 0.0);
        out
    }
}

/// Stretches an interleaved stereo buffer using the selected [`DoubleStretchMode`].
pub fn stretch_window(
    interleaved: &[f32],
    sample_rate: u32,
    tempo_ratio: f64,
    mode: DoubleStretchMode,
) -> Vec<f32> {
    match mode {
        DoubleStretchMode::MasterTempo => {
            SignalsmithStretcher.stretch_stereo(interleaved, sample_rate, tempo_ratio)
        }
        DoubleStretchMode::Repitch => {
            RubatoVarispeedStretcher.stretch_stereo(interleaved, sample_rate, tempo_ratio)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    fn stereo_tone(freq: f64, sr: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                #[allow(clippy::cast_possible_truncation)]
                let s = (0.4 * (TAU * freq * i as f64 / f64::from(sr)).sin()) as f32;
                [s, -s]
            })
            .collect()
    }

    fn tone_snr_db(interleaved: &[f32], freq: f64, sr: u32) -> f64 {
        let frames = interleaved.len() / 2;
        let edge = sr as usize / 2;
        let range = edge..frames.saturating_sub(edge);
        let w = TAU * freq / f64::from(sr);
        let (mut ss, mut cc, mut sc, mut ys, mut yc) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for n in range.clone() {
            let y = f64::from(interleaved[n * 2]);
            let (sn, cs) = ((w * n as f64).sin(), (w * n as f64).cos());
            ss += sn * sn;
            cc += cs * cs;
            sc += sn * cs;
            ys += y * sn;
            yc += y * cs;
        }
        let det = ss * cc - sc * sc;
        let a = (ys * cc - yc * sc) / det;
        let b = (yc * ss - ys * sc) / det;
        let (mut sig, mut err) = (0.0, 0.0);
        for n in range {
            let y = f64::from(interleaved[n * 2]);
            let fit = a * (w * n as f64).sin() + b * (w * n as f64).cos();
            sig += fit * fit;
            err += (y - fit).powi(2);
        }
        10.0 * (sig / err.max(1e-12)).log10()
    }

    #[test]
    fn identity_ratio_passes_audio_through_bit_identically() {
        let input = stereo_tone(440.0, 48_000, 12_000);
        for mode in [DoubleStretchMode::MasterTempo, DoubleStretchMode::Repitch] {
            let out = stretch_window(&input, 48_000, 1.000_02, mode);
            assert_eq!(out, input);
        }
    }

    #[test]
    fn master_tempo_preserves_exact_frame_count_and_pitch() {
        let sr = 48_000;
        let frames = sr as usize * 3;
        let input = stereo_tone(440.0, sr, frames);
        for ratio in [1.04, 0.95] {
            let out = stretch_window(&input, sr, ratio, DoubleStretchMode::MasterTempo);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let expected = (frames as f64 / ratio).round() as usize;
            assert_eq!(out.len(), expected * 2);
            let snr = tone_snr_db(&out, 440.0, sr);
            assert!(
                snr > 50.0,
                "expected clean unshifted 440 Hz pitch, got {snr:.1} dB"
            );
        }
    }

    #[test]
    fn repitch_shifts_pitch_proportionally_and_keeps_exact_frame_count() {
        let sr = 48_000;
        let frames = sr as usize * 3;
        let input = stereo_tone(440.0, sr, frames);
        let ratio = 1.05;
        let out = stretch_window(&input, sr, ratio, DoubleStretchMode::Repitch);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let expected = (frames as f64 / ratio).round() as usize;
        assert_eq!(out.len(), expected * 2);
        let shifted_snr = tone_snr_db(&out, 440.0 * ratio, sr);
        assert!(
            shifted_snr > 80.0,
            "expected shifted frequency {:.1} Hz, got {shifted_snr:.1} dB",
            440.0 * ratio
        );
    }
}
