//! Bounded, drop-anchored window decoding and resampling.
//!
//! Decodes only `[anchor_sec - pre_sec, anchor_sec + post_sec]` from an audio file
//! (via `Symphonia` sample-accurate seek, falling back to `overtone-ffmpeg` for
//! unsupported codecs), mixes to stereo, resamples to `target_sr`, and pads
//! leading or trailing silence when the requested window extends outside the
//! track's bounds so `anchor_sec` always lands at exact frame `pre_frames`.

use std::path::Path;
use std::time::Duration;

use crate::AudioError;
use crate::analysis::decode::Decoder;
use crate::analysis::source::Source;
use crate::resample::{StereoResampler, downmix_to_stereo};

/// Decoded stereo window anchored at an exact drop/cue sample index.
#[derive(Debug, Clone)]
pub struct DecodedWindow {
    /// Interleaved stereo `f32` samples at `sample_rate`, length `total_frames * 2`.
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    /// Exact stereo frame index inside `samples` corresponding to `anchor_sec`.
    pub anchor_frame: usize,
}

impl DecodedWindow {
    pub fn total_frames(&self) -> usize {
        self.samples.len() / 2
    }
}

/// Decodes a bounded stereo window `[anchor_sec - pre_sec, anchor_sec + post_sec]`
/// from `path` at `target_sr`, guaranteeing `anchor_frame == round(pre_sec * target_sr)`.
pub fn decode_deck_window(
    path: &Path,
    anchor_sec: f64,
    pre_sec: f64,
    post_sec: f64,
    target_sr: u32,
) -> Result<DecodedWindow, AudioError> {
    let target_sr = target_sr.max(8_000);
    let pre_sec = pre_sec.max(0.0);
    let post_sec = post_sec.max(0.0);

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let pre_frames = (pre_sec * f64::from(target_sr)).round() as usize;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let post_frames = (post_sec * f64::from(target_sr)).round() as usize;
    let total_frames = pre_frames + post_frames;

    if total_frames == 0 {
        return Ok(DecodedWindow {
            samples: Vec::new(),
            sample_rate: target_sr,
            anchor_frame: 0,
        });
    }

    let req_start_sec = anchor_sec - pre_sec;
    let req_end_sec = anchor_sec + post_sec;
    if req_end_sec <= 0.0 {
        return Ok(DecodedWindow {
            samples: vec![0.0_f32; total_frames * 2],
            sample_rate: target_sr,
            anchor_frame: pre_frames,
        });
    }

    let (leading_pad_frames, file_start_sec) = if req_start_sec < 0.0 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let pad = ((-req_start_sec) * f64::from(target_sr)).round() as usize;
        (pad.min(total_frames), 0.0)
    } else {
        (0, req_start_sec)
    };

    let frames_to_decode = total_frames.saturating_sub(leading_pad_frames);
    let mut out = vec![0.0_f32; leading_pad_frames * 2];
    out.reserve(frames_to_decode * 2 + 4096);

    if frames_to_decode > 0 {
        let mut source = open_window_source(path, file_start_sec)?;
        let mut resampler = StereoResampler::new(source.info().sample_rate_hz.max(1), target_sr);
        let mut stereo = Vec::with_capacity(16_384);

        while out.len() / 2 < total_frames {
            if let Some(block) = source.next_block()? {
                if block.sample_rate > 0 {
                    resampler.set_source_rate(block.sample_rate, &mut out);
                }
                stereo.clear();
                downmix_to_stereo(block.samples, block.channels, &mut stereo);
                resampler.push(&stereo, &mut out);
            } else {
                resampler.finish(&mut out);
                break;
            }
        }
    }

    // Pad trailing silence if the window extends past EOF, or truncate any extra decoded tail.
    out.resize(total_frames * 2, 0.0);

    Ok(DecodedWindow {
        samples: out,
        sample_rate: target_sr,
        anchor_frame: pre_frames,
    })
}

fn open_window_source(path: &Path, start_sec: f64) -> Result<Source, AudioError> {
    match Decoder::open(path) {
        Ok(mut decoder) => {
            if start_sec > 0.0 {
                let sr = f64::from(decoder.info().sample_rate_hz.max(1));
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let start_frame = (start_sec * sr).round() as u64;
                decoder.seek_to_frame(start_frame)?;
            }
            Ok(Source::Symphonia(decoder))
        }
        Err(AudioError::UnsupportedCodec { .. }) => {
            let ffmpeg = overtone_ffmpeg::Ffmpeg::locate().map_err(|err| AudioError::Decode {
                path: path.to_path_buf(),
                message: err.to_string(),
            })?;
            let start = (start_sec > 0.0).then(|| Duration::from_secs_f64(start_sec));
            Source::ffmpeg_from(&ffmpeg, path, start)
        }
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use overtone_testkit::{Fixture, Signal, write_fixture};
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn pads_leading_and_trailing_silence_while_keeping_anchor_exact() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("short.wav");
        // Signal::cd is 2.0 seconds at 44.1 kHz.
        write_fixture(&path, &Signal::cd(1_000.0), Fixture::Wav { bits: 16 }).expect("fixture");

        // Request anchor at 0.5 s with 1.0 s pre-roll (starts at -0.5 s -> 0.5 s leading silence)
        // and 2.5 s post-drop (ends at 3.0 s -> 1.0 s trailing silence past 2.0 s EOF).
        let sr = 48_000;
        let win = decode_deck_window(&path, 0.5, 1.0, 2.5, sr).expect("decode");
        assert_eq!(win.anchor_frame, 48_000);
        assert_eq!(win.total_frames(), 48_000 * 7 / 2);

        // First 0.45 s must be exact silence.
        assert!(win.samples[..40_000].iter().all(|&s| s == 0.0));
        // Audio around the anchor (0.5 s in file -> frame 48_000 in window) must be active.
        let anchor_peak = win.samples[48_000 * 2..49_000 * 2]
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);
        assert!(
            anchor_peak > 0.1,
            "expected signal at anchor, got {anchor_peak}"
        );
        // Last 0.9 s (after 2.0 s EOF -> window 2.5 s..3.5 s) must be silence.
        assert!(win.samples[130_000 * 2..].iter().all(|&s| s == 0.0));
    }
}
