//! lossprint's input pipeline, ported so the Core ML backend can feed the
//! model: native-rate decoding of up to six 14.5 s windows, then a
//! dual-resolution mid/side log-magnitude spectrogram of each.
//!
//! Ported from lossprint 1.1.0 (`src/audio.rs` and `src/spectrogram.rs`,
//! Copyright (c) 2026 Max Johnson, MIT License; see THIRD-PARTY-NOTICES.md),
//! where it is private. The model's weights were trained on exactly this
//! transform, so change nothing here without re-checking against tract: the
//! `coreml_matches_tract` test and the `lossprint_backends` example.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::fs::File;
use std::sync::{Arc, Mutex, PoisonError};

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::audio::well_known::{CODEC_ID_PCM_ALAW, CODEC_ID_PCM_MULAW};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::default::get_probe;

const MIN_SECONDS: usize = 2;
const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 384_000;
/// Analysis windows are 14.5 seconds, the length the model was evaluated on.
const WINDOW_HALF_SECONDS: usize = 29;
const MAX_WINDOWS: usize = 6;

/// Input planes: mid and side at the long window, then mid and side at the
/// short window, upsampled onto the long window's frequency grid.
pub const CHANNELS: usize = 4;
pub const N_BINS: usize = 1024;
const SHORT_BINS: usize = N_BINS / 4;
/// `clamp(20 * log10(0 + 1e-7), -100, 40) / 50`: the value of a silent bin.
const SILENCE: f32 = -2.0;

/// Why a file can't be scored. Every case also stops tract.
#[derive(Debug)]
pub struct Unreadable;

/// One analysis window of planar samples.
pub struct Clip {
    pub channels: Vec<Vec<f32>>,
    pub sample_rate: u32,
    pub start_sec: f32,
    pub end_sec: f32,
}

fn window_len(sample_rate: u32) -> usize {
    sample_rate as usize * WINDOW_HALF_SECONDS / 2
}

/// Plan `(start, len)` windows over `total` frames. A track up to one window
/// long is scored whole; a longer track gets up to six evenly spaced windows
/// inside its middle 92%, the policy the model was evaluated with.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Non-negative, below `total`.
fn window_plan(total: usize, sample_rate: u32) -> Vec<(usize, usize)> {
    let len = window_len(sample_rate);
    if total <= len {
        return vec![(0, total)];
    }
    let lo = 0.04 * total as f64;
    let hi = 0.96 * total as f64 - len as f64;
    if hi > lo {
        let step = (hi - lo) / (MAX_WINDOWS - 1) as f64;
        (0..MAX_WINDOWS)
            .map(|index| ((lo + index as f64 * step).floor() as usize, len))
            .collect()
    } else {
        let start = lo.floor() as usize;
        vec![(start, len.min(total - start))]
    }
}

/// Decode the analysis windows without resampling, downmixing, or
/// requantizing.
pub fn decode_file(file: File) -> Result<Vec<Clip>, Unreadable> {
    let stream = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut format = get_probe()
        .probe(
            &Hint::default(),
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|_| Unreadable)?;
    let track = format.default_track(TrackType::Audio).ok_or(Unreadable)?;
    let codec = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or(Unreadable)?;
    if codec.codec == CODEC_ID_PCM_ALAW || codec.codec == CODEC_ID_PCM_MULAW {
        return Err(Unreadable);
    }
    let sample_rate = codec.sample_rate.ok_or(Unreadable)?;
    let channel_count = codec.channels.as_ref().ok_or(Unreadable)?.count();
    if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate)
        || !(1..=2).contains(&channel_count)
    {
        return Err(Unreadable);
    }
    let declared = track
        .num_frames
        .filter(|&frames| frames > 0)
        .map(|frames| usize::try_from(frames).unwrap_or(usize::MAX));
    let mut decoder = crate::analysis::decode::codecs()
        .make_audio_decoder(codec, &AudioDecoderOptions::default())
        .map_err(|_| Unreadable)?;

    let min_frames = MIN_SECONDS * sample_rate as usize;
    // A container that declares its length lets the windows be planned up
    // front, so only their samples are kept in memory.
    let plan = match declared {
        Some(total) if total < min_frames => return Err(Unreadable),
        Some(total) => window_plan(total, sample_rate),
        None => vec![(0, usize::MAX)],
    };
    let mut windows = plan
        .iter()
        .map(|&(start, len)| {
            let capacity = len.min(window_len(sample_rate));
            let channels = (0..channel_count)
                .map(|_| Vec::with_capacity(capacity))
                .collect::<Vec<_>>();
            (start, len, channels)
        })
        .collect::<Vec<_>>();
    let stop = windows
        .iter()
        .map(|(start, len, _)| start.saturating_add(*len))
        .max()
        .unwrap_or(0);

    let mut scratch = vec![Vec::<f32>::new(); channel_count];
    let mut position = 0_usize;
    while position < stop {
        let Some(packet) = format.next_packet().map_err(|_| Unreadable)? else {
            break;
        };
        let decoded = decoder.decode(&packet).map_err(|_| Unreadable)?;
        let frames = decoded.frames();
        if frames == 0 {
            continue;
        }
        for plane in &mut scratch {
            plane.clear();
            plane.resize(frames, 0.0);
        }
        decoded.copy_to_slice_planar::<f32, _>(&mut scratch);
        let end = position + frames;
        for (start, len, channels) in &mut windows {
            let lo = (*start).max(position);
            let hi = start.saturating_add(*len).min(end);
            if lo < hi {
                for (channel, plane) in channels.iter_mut().zip(&scratch) {
                    channel.extend_from_slice(&plane[lo - position..hi - position]);
                }
            }
        }
        position = end;
    }
    if position == 0 {
        return Err(Unreadable);
    }

    let clips = if declared.is_some() {
        windows
            .into_iter()
            .filter_map(|(start, _, channels)| finish(channels, start, min_frames, sample_rate))
            .collect::<Vec<_>>()
    } else {
        // The whole track was read; slice its windows now that the length is known.
        let (_, _, channels) = windows.pop().expect("one whole-track window was planned");
        let total = channels.iter().map(Vec::len).min().unwrap_or(0);
        window_plan(total, sample_rate)
            .into_iter()
            .filter_map(|(start, len)| {
                let window = channels
                    .iter()
                    .map(|channel| channel[start..start + len].to_vec())
                    .collect();
                finish(window, start, min_frames, sample_rate)
            })
            .collect()
    };
    if clips.is_empty() {
        return Err(Unreadable);
    }
    Ok(clips)
}

/// Trim a window to what every channel received; drop it if the container
/// promised more audio than it held.
fn finish(
    mut channels: Vec<Vec<f32>>,
    start_frame: usize,
    min_frames: usize,
    sample_rate: u32,
) -> Option<Clip> {
    let frames = channels.iter().map(Vec::len).min().unwrap_or(0);
    if frames < min_frames {
        return None;
    }
    for channel in &mut channels {
        channel.truncate(frames);
    }
    let sr = sample_rate as f32;
    Some(Clip {
        channels,
        sample_rate,
        start_sec: start_frame as f32 / sr,
        end_sec: (start_frame + frames) as f32 / sr,
    })
}

/// FFT plans per sample rate, built once.
#[derive(Default)]
pub struct TransformCache {
    transforms: Mutex<HashMap<u32, Arc<Transform>>>,
}

impl TransformCache {
    pub fn get(&self, sample_rate: u32) -> Arc<Transform> {
        let mut transforms = self
            .transforms
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::clone(
            transforms
                .entry(sample_rate)
                .or_insert_with(|| Arc::new(Transform::new(sample_rate))),
        )
    }
}

pub struct Transform {
    hop: usize,
    long_window: Vec<f32>,
    short_window: Vec<f32>,
    long_fft: Arc<dyn Fft<f32>>,
    short_fft: Arc<dyn Fft<f32>>,
}

/// The model's fixed FFT size for a sample-rate family.
fn fft_size(sample_rate: u32) -> usize {
    if sample_rate <= 50_000 {
        2048
    } else if sample_rate <= 100_000 {
        4096
    } else {
        8192
    }
}

/// STFT frames in `samples` without centering; zero below one FFT of audio.
fn frames_in(samples: usize, n_fft: usize) -> usize {
    if samples < n_fft {
        0
    } else {
        (samples - n_fft) / (n_fft / 4) + 1
    }
}

/// Frames in the spectrogram of `clip`, without computing it.
pub fn frame_count(clip: &Clip) -> usize {
    let samples = clip.channels.iter().map(Vec::len).min().unwrap_or(0);
    frames_in(samples, fft_size(clip.sample_rate))
}

fn periodic_hann(len: usize) -> Vec<f32> {
    (0..len)
        .map(|index| 0.5_f32 - 0.5_f32 * (2.0_f32 * PI * index as f32 / len as f32).cos())
        .collect()
}

fn log_magnitude(magnitude: f32) -> f32 {
    (20.0_f32 * (magnitude + 1e-7_f32).log10()).clamp(-100.0, 40.0) / 50.0
}

impl Transform {
    fn new(sample_rate: u32) -> Self {
        let n_fft = fft_size(sample_rate);
        let mut planner = FftPlanner::new();
        Self {
            hop: n_fft / 4,
            long_window: periodic_hann(n_fft),
            short_window: periodic_hann(n_fft / 4),
            long_fft: planner.plan_fft_forward(n_fft),
            short_fft: planner.plan_fft_forward(n_fft / 4),
        }
    }

    /// Return one `[4, 1024, frames]` window in row-major order with its
    /// frame count. Every channel must hold at least one FFT of samples.
    pub fn write_window(&self, channels: &[Vec<f32>]) -> (Vec<f32>, usize) {
        debug_assert!((1..=2).contains(&channels.len()));
        let n_fft = self.long_window.len();
        let samples = channels.iter().map(Vec::len).min().unwrap_or(0);
        let frames = frames_in(samples, n_fft);
        debug_assert!(frames > 0);
        let plane = N_BINS * frames;

        let mut output = vec![SILENCE; CHANNELS * plane];
        let mut buffer = vec![Complex32::new(0.0, 0.0); n_fft];
        let mut scratch = vec![
            Complex32::new(0.0, 0.0);
            self.long_fft
                .get_inplace_scratch_len()
                .max(self.short_fft.get_inplace_scratch_len())
        ];
        let (long, short) = output.split_at_mut(2 * plane);
        let (long_mid, long_side) = long.split_at_mut(plane);
        let (short_mid, short_side) = short.split_at_mut(plane);

        if let [mono] = channels {
            let mid = |index: usize| mono[index];
            self.write_plane(false, &mid, long_mid, frames, &mut buffer, &mut scratch);
            self.write_plane(true, &mid, short_mid, frames, &mut buffer, &mut scratch);
            // A mono file has an all-zero side channel, which is `SILENCE`.
        } else {
            let (left, right) = (&channels[0], &channels[1]);
            // Written as lossprint writes it, so the input matches bit for bit.
            #[allow(clippy::manual_midpoint)]
            let mid = |index: usize| (left[index] + right[index]) * 0.5_f32;
            let side = |index: usize| (left[index] - right[index]) * 0.5_f32;
            self.write_plane(false, &mid, long_mid, frames, &mut buffer, &mut scratch);
            self.write_plane(false, &side, long_side, frames, &mut buffer, &mut scratch);
            self.write_plane(true, &mid, short_mid, frames, &mut buffer, &mut scratch);
            self.write_plane(true, &side, short_side, frames, &mut buffer, &mut scratch);
        }
        (output, frames)
    }

    /// Fill one `[1024, frames]` plane. The short window shares the long
    /// window's hop and frame starts; each of its bins is repeated four times
    /// so bin `k` sits at the same frequency as long-window bin `k`.
    fn write_plane<F>(
        &self,
        short: bool,
        sample: &F,
        output: &mut [f32],
        frames: usize,
        buffer: &mut [Complex32],
        scratch: &mut [Complex32],
    ) where
        F: Fn(usize) -> f32,
    {
        let (fft, window, bins, repeat) = if short {
            (
                &self.short_fft,
                &self.short_window,
                SHORT_BINS,
                N_BINS / SHORT_BINS,
            )
        } else {
            (&self.long_fft, &self.long_window, N_BINS, 1)
        };
        let buffer = &mut buffer[..window.len()];
        for frame in 0..frames {
            let start = frame * self.hop;
            for (offset, slot) in buffer.iter_mut().enumerate() {
                *slot = Complex32::new(sample(start + offset) * window[offset], 0.0);
            }
            fft.process_with_scratch(buffer, scratch);
            for (bin, value) in buffer[..bins].iter().enumerate() {
                let value = log_magnitude(value.norm());
                for row in bin * repeat..(bin + 1) * repeat {
                    output[row * frames + frame] = value;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(sample_rate: u32, hz: f32, samples: usize) -> Vec<f32> {
        (0..samples)
            .map(|index| (2.0 * PI * hz * index as f32 / sample_rate as f32).sin())
            .collect()
    }

    fn frame_count_of(samples: usize, sample_rate: u32) -> usize {
        frames_in(samples, fft_size(sample_rate))
    }

    #[test]
    fn frame_counts_match_an_uncentered_stft() {
        assert_eq!(frame_count_of(2047, 44_100), 0);
        assert_eq!(frame_count_of(2048, 44_100), 1);
        assert_eq!(frame_count_of(2048 + 512, 44_100), 2);
        // A full 14.5 s window at each standard rate lands on one of the two
        // frame counts the Core ML model takes.
        for rate in [44_100, 88_200, 176_400] {
            assert_eq!(frame_count_of(window_len(rate), rate), 1245, "{rate} Hz");
        }
        for rate in [48_000, 96_000, 192_000] {
            assert_eq!(frame_count_of(window_len(rate), rate), 1356, "{rate} Hz");
        }
    }

    #[test]
    fn window_plans_match_lossprint() {
        assert_eq!(window_plan(639_450, 44_100), vec![(0, 639_450)]);
        let plan = window_plan(20 * 44_100, 44_100);
        assert_eq!(plan.len(), 6);
        assert_eq!(plan[0].0, 35_280);
        assert_eq!(plan[5].0, 207_270);
        assert_eq!(window_plan(15 * 44_100, 44_100), vec![(26_460, 635_040)]);
    }

    #[test]
    fn silence_hits_the_log_floor() {
        assert_eq!(log_magnitude(0.0), SILENCE);
        assert!(log_magnitude(1.0).abs() < 1e-6);
    }

    #[test]
    fn a_tone_peaks_in_the_same_bin_at_both_resolutions() {
        let rate = 48_000;
        let transform = Transform::new(rate);
        // Bin 200 of a 2048-point FFT at 48 kHz is 4,687.5 Hz.
        let channel = tone(rate, 200.0 * 48_000.0 / 2048.0, 2048 + 512 * 7);
        let (output, frames) = transform.write_window(&[channel.clone(), channel]);
        let plane = N_BINS * frames;
        for start in [0, 2 * plane] {
            let peak = (0..N_BINS)
                .max_by(|&a, &b| output[start + a * frames].total_cmp(&output[start + b * frames]))
                .unwrap();
            assert!((198..=203).contains(&peak), "peak bin {peak}");
        }
        // Identical channels have no side signal.
        assert!(output[plane..2 * plane].iter().all(|&v| v == SILENCE));
    }
}
