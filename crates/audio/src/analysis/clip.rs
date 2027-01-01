//! A short stretch of a recording as mono audio.

use std::path::Path;
use std::time::Duration;

use overtone_ffmpeg::{DecodeOptions, Ffmpeg};

use super::decode::Decoder;
use crate::AudioError;
use crate::resample::{StereoResampler, downmix_to_mono};

/// Decodes up to `seconds` of `path` from `start_sec`, mixed to mono at
/// `rate`, with Symphonia, or with ffmpeg when Symphonia can't decode it and
/// `fallback` is given. Shorter (or empty) when the recording ends first.
pub fn mono_clip(
    path: &Path,
    start_sec: f64,
    seconds: f64,
    rate: u32,
    fallback: Option<&Ffmpeg>,
) -> Result<Vec<f32>, AudioError> {
    let start = Duration::try_from_secs_f64(start_sec.max(0.0)).unwrap_or_default();
    match clip_symphonia(path, start, seconds, rate) {
        Ok(clip) => Ok(clip),
        Err(err) => match fallback {
            Some(ffmpeg) => clip_ffmpeg(path, start, seconds, rate, ffmpeg).map_err(|_| err),
            None => Err(err),
        },
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clips are seconds long"
)]
fn frames(seconds: f64, rate: u32) -> usize {
    (seconds.max(0.0) * f64::from(rate)).round() as usize
}

fn clip_symphonia(
    path: &Path,
    start: Duration,
    seconds: f64,
    rate: u32,
) -> Result<Vec<f32>, AudioError> {
    let mut decoder = Decoder::open(path)?;
    let source_rate = decoder.info().sample_rate_hz;
    decoder.seek_to_frame(frames(start.as_secs_f64(), source_rate) as u64)?;
    let wanted = frames(seconds, source_rate);
    let mut mono = Vec::with_capacity(wanted);
    while mono.len() < wanted
        && let Some(block) = decoder.next_block()?
    {
        downmix_to_mono(block.samples, block.channels, &mut mono);
    }
    mono.truncate(wanted);

    // The resampler takes stereo, so the clip goes in as both sides.
    let both: Vec<f32> = mono.iter().flat_map(|&s| [s, s]).collect();
    let mut resampled = Vec::new();
    let mut resampler = StereoResampler::new(source_rate, rate);
    resampler.push(&both, &mut resampled);
    resampler.finish(&mut resampled);
    Ok(resampled.into_iter().step_by(2).collect())
}

fn clip_ffmpeg(
    path: &Path,
    start: Duration,
    seconds: f64,
    rate: u32,
    ffmpeg: &Ffmpeg,
) -> Result<Vec<f32>, AudioError> {
    let decode_error = |err: overtone_ffmpeg::FfmpegError| AudioError::Decode {
        path: path.to_path_buf(),
        message: err.to_string(),
    };
    let options = DecodeOptions {
        sample_rate: Some(rate),
        channels: Some(1),
        start: Some(start),
    };
    let mut pcm = ffmpeg.decode(path, &options).map_err(decode_error)?;
    let mut clip = vec![0.0; frames(seconds, rate)];
    let mut filled = 0;
    while filled < clip.len() {
        let read = pcm.read(&mut clip[filled..]).map_err(decode_error)?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    clip.truncate(filled);
    Ok(clip)
}

#[cfg(test)]
mod tests {
    use overtone_testkit::{Fixture, Signal, write_fixture};

    use super::*;

    #[test]
    fn cuts_the_requested_stretch_and_stops_at_the_end() {
        let dir = tempfile::TempDir::new().expect("dir");
        let path = dir.path().join("Set.wav");
        let signal = Signal {
            seconds: 5.0,
            ..Signal::cd(6_000.0)
        };
        write_fixture(&path, &signal, Fixture::Wav { bits: 16 }).expect("fixture");

        let whole = mono_clip(&path, 0.0, 5.0, 16_000, None).expect("whole");
        let middle = mono_clip(&path, 2.0, 1.0, 16_000, None).expect("middle");
        assert_eq!((whole.len(), middle.len()), (80_000, 16_000));
        // Away from the edges, where the filter has no neighbors to use.
        let error = whole[32_000 + 2_000..48_000 - 2_000]
            .iter()
            .zip(&middle[2_000..])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(error < 0.01, "{error}");

        let end = mono_clip(&path, 4.5, 12.0, 16_000, None).expect("end");
        assert_eq!(end.len(), 8_000);
        assert!(
            mono_clip(&path, 60.0, 12.0, 16_000, None)
                .expect("past")
                .is_empty()
        );
    }
}
