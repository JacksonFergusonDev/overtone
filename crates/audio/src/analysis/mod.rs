//! Decoding, spectral quality analysis, waveform peaks, and spectrograms.
//! Owned by the spectral analysis work package.
//!
//! [`analyze`] decodes a file once, read-only, and accumulates everything in
//! the same pass: a Welch-averaged spectrum with a peak-hold for the
//! verdict, waveform peaks for the scrub bar, sample peaks and clipping
//! runs, and optionally a spectrogram PNG. See [`verdict`] for how the
//! spectrum becomes a [`QualityVerdict`] and
//! `engineering/decisions/audio-quality-analysis.md` for the measurements
//! behind the thresholds.
//!
//! Verdicts only flag tracks for a human to check by ear and spectrogram.
//! Nothing here deletes, moves, or rewrites audio.

pub mod activity;
pub mod beats;
pub mod bit_depth;
pub mod decode;
pub mod dj_set;
pub mod duplicates;
#[cfg(target_os = "macos")]
mod embedded_model;
pub mod fingerprint;
pub mod frame_grid;
pub mod key;
pub mod lame_header;
#[cfg(feature = "bench-records")]
#[doc(hidden)]
pub mod record;
pub mod second_opinion;
pub(crate) mod source;
mod spectrogram;
mod spectrum;
mod true_peak;
pub mod verdict;
mod waveform;
mod window;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use overtone_ffmpeg::Ffmpeg;
use overtone_model::{
    ForensicFrameGrid, ForensicOpusEdge, ForensicWall, LoudnessReport, MusicalKey, QualityReport,
    QualityVerdict, ReviewStatus, TrackForensics, UnixMillis, WallShape,
};

use source::Source;

pub use decode::{Decoder, StreamInfo};
pub use spectrogram::{SPECTROGRAM_BOTTOM_DB, SPECTROGRAM_TOP_DB, SpectrogramOptions};
pub use verdict::{SpectralFeatures, Wall, WallKind};
pub use waveform::{WAVEFORM_BUCKETS, WAVEFORM_ENCODING_VERSION, Waveform};

use crate::AudioError;

/// Version of the analyzer's heuristics. Bump it whenever thresholds or
/// measurements change, so stored reports from older versions are re-run.
pub const ANALYZER_VERSION: u32 = 9;

/// Points in [`Analysis::spectrum_summary`].
pub const SPECTRUM_SUMMARY_POINTS: usize = 512;

/// Samples at or above this magnitude count as full scale for clipping.
/// 16-bit full scale is 32767/32768 = 0.99997.
const CLIP_LEVEL: f32 = 0.9999;
/// Consecutive full-scale samples in one channel that count as a clip.
const CLIP_RUN: u32 = 3;

/// Options for [`analyze`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnalysisOptions {
    /// Also render a spectrogram PNG from the same pass.
    pub spectrogram: Option<SpectrogramOptions>,
    /// ffmpeg to decode with when Symphonia can't (HE-AAC, Opus, WMA,
    /// damaged files). `None` records such files as Unchecked.
    pub fallback: Option<Ffmpeg>,
    /// Leave out loudness, true peak, and sample peak, which cost about as
    /// much as the rest of the pass. For re-renders of a track whose stored
    /// loudness is still current; [`Analysis::loudness`] is then empty.
    pub skip_loudness: bool,
    /// Also estimate the musical key ([`key`]) from the same pass. The
    /// result is in [`Analysis::key`].
    pub key: bool,
    /// Also score WAV, AIFF, and FLAC files with the trained model
    /// ([`second_opinion`]) and weigh its opinion into the verdict. Costs
    /// about 0.3 s per track on macOS (Core ML) and about 2 s of CPU
    /// elsewhere (tract).
    pub model: bool,
}

/// Everything one analysis pass produces.
#[derive(Debug, Clone)]
pub struct Analysis {
    /// Verdict for the library, with `review` set to Unreviewed.
    pub report: QualityReport,
    /// Measurements behind the verdict.
    pub features: SpectralFeatures,
    pub stream: StreamInfo,
    pub waveform: Waveform,
    /// Mean spectrum in dB, [`SPECTRUM_SUMMARY_POINTS`] values from 0 Hz to
    /// Nyquist, for the UI's spectrum view.
    pub spectrum_summary: Vec<f32>,
    pub duration_ms: u64,
    pub sample_rate_hz: u32,
    /// Sample peak per channel (linear, 1.0 = full scale).
    pub channel_peaks: Vec<f32>,
    /// Runs of at least three consecutive full-scale samples in one channel.
    pub clipped_runs: u64,
    /// Damaged packets the decoder skipped.
    pub skipped_packets: u64,
    /// Whether the audio was decoded by ffmpeg because Symphonia couldn't.
    pub decoded_by_ffmpeg: bool,
    /// Zero padding in a file declaring more than 16 bits, when found. Also
    /// appended to the report's reason.
    pub bit_depth: Option<bit_depth::BitDepthFinding>,
    /// Loudness, true peak, clipping, and leading silence.
    pub loudness: LoudnessReport,
    /// The estimated key when [`AnalysisOptions::key`] was set: `None`
    /// inside for silence, or a sample rate too low to analyse.
    pub key: Option<Option<MusicalKey>>,
    /// The spectral summaries the verdict was drawn from, for
    /// `record::SpectralRecord`.
    #[cfg(feature = "bench-records")]
    pub(crate) summary: spectrum::Summary,
}

/// Samples below this magnitude (-60 dBFS) count as silence.
const SILENCE_LEVEL: f32 = 0.001;

/// Decodes `path` read-only and analyzes it in one pass.
///
/// A panic anywhere in decoding or analysis is caught and returned as
/// [`AudioError::Panicked`], so one hostile file can't take down a batch.
/// (This relies on unwinding; a `panic = "abort"` profile defeats it.)
pub fn analyze(path: &Path, options: &AnalysisOptions) -> Result<Analysis, AudioError> {
    let mut analysis = analyze_spectrum(path, options)?;
    if options.model
        && analysis.report.verdict != QualityVerdict::Unchecked
        && second_opinion::applies_to(analysis.stream.format)
    {
        // A panic inside the model leaves the spectral verdict standing.
        if let Ok(Some(opinion)) = catch_unwind(AssertUnwindSafe(|| second_opinion::score(path))) {
            second_opinion::combine(&mut analysis.report, opinion, analysis.sample_rate_hz);
        }
    }
    Ok(analysis)
}

/// Points in [`TrackForensics::mean_db`] and [`TrackForensics::hold_db`].
pub const FORENSICS_PROFILE_POINTS: usize = 256;

/// On-demand forensic evidence for a single track (aligned Mean + Peak-Hold
/// profiles, detected wall/shelf/Opus details, confirming frame-grid segment
/// timestamps, partly-padded 24-bit spans, and optional per-window model
/// scores). Skips loudness and PNG rendering.
pub fn inspect_forensics(
    path: &Path,
    include_model: bool,
    fallback: Option<&Ffmpeg>,
) -> Result<TrackForensics, AudioError> {
    let first = guarded(path, || {
        forensics_from_source(path, Source::Symphonia(Decoder::open(path)?))
    });
    let (mut forensics, format) = match (first, fallback) {
        (Ok(res), _) => res,
        (Err(err), Some(ffmpeg)) => guarded(path, || {
            forensics_from_source(path, Source::ffmpeg(ffmpeg, path)?)
        })
        .map_err(|_| err)?,
        (Err(err), None) => return Err(err),
    };
    if include_model
        && second_opinion::applies_to(format)
        && let Ok(windows) = catch_unwind(AssertUnwindSafe(|| second_opinion::score_windows(path)))
    {
        forensics.model_windows = windows;
    }
    Ok(forensics)
}

fn forensics_from_source(
    path: &Path,
    mut decoder: Source,
) -> Result<(TrackForensics, overtone_model::AudioFormat), AudioError> {
    let mut sample_rate = decoder.info().sample_rate_hz;
    let declared_bits = decoder.info().bits_per_sample;
    let format = decoder.info().format;
    let mut welch = None;
    let mut mono = Vec::new();
    let mut grid: Option<frame_grid::GridCapture> = None;
    let mut depth: Option<bit_depth::BitDepthCheck> = None;

    while let Some(block) = decoder.next_block()? {
        let channels = block.channels;
        if welch.is_none() {
            if sample_rate == 0 {
                sample_rate = block.sample_rate;
            }
            if sample_rate == 0 {
                return Err(AudioError::Decode {
                    path: path.to_path_buf(),
                    message: "unknown sample rate".into(),
                });
            }
            welch = Some(spectrum::Welch::new(sample_rate));
            grid = should_capture_grid(format, sample_rate)
                .then(|| frame_grid::GridCapture::for_rate(sample_rate));
            depth = bit_depth::BitDepthCheck::new(declared_bits, sample_rate, channels);
        }
        if let Some(check) = depth.as_mut() {
            check.push(block.samples);
        }
        mono.clear();
        match channels {
            1 => mono.extend_from_slice(block.samples),
            2 => {
                let (pairs, _) = block.samples.as_chunks::<2>();
                mono.reserve(pairs.len());
                for &[l, r] in pairs {
                    mono.push(f32::midpoint(l, r));
                }
            }
            n if n > 2 => {
                let scale = 1.0 / n as f32;
                mono.reserve(block.samples.len() / n);
                for frame in block.samples.chunks_exact(n) {
                    mono.push(frame.iter().sum::<f32>() * scale);
                }
            }
            _ => {}
        }
        if let Some(capture) = grid.as_mut() {
            capture.push(&mono);
        }
        if let Some(w) = welch.as_mut() {
            w.push(&mono, &mut |_| {});
        }
    }

    let frames = decoder.decoded_frames();
    if !decoder.decoded_by_ffmpeg() {
        check_full_length(path, decoder.info(), frames)?;
    }
    if frames == 0 {
        return Err(AudioError::Decode {
            path: path.to_path_buf(),
            message: "no audio frames decoded".into(),
        });
    }
    let welch = welch.unwrap_or_else(|| spectrum::Welch::new(sample_rate.max(1)));
    let summary = welch.finish();
    let duration_secs = frames as f64 / f64::from(sample_rate);
    let bitrate_kbps = decoder.bitrate_kbps(duration_secs);
    let info = decoder.info().clone();
    let lame_lowpass_hz = (info.format == overtone_model::AudioFormat::Mp3)
        .then(|| lame_header::read(path).and_then(|h| h.lowpass_hz))
        .flatten();
    let frame_grid_check = finish_grid(grid, info.format, sample_rate, bitrate_kbps);
    let judgement = verdict::judge(
        &summary,
        &verdict::Context {
            format: info.format,
            sample_rate,
            bitrate_kbps,
            frame_grid: frame_grid_check.clone(),
            lame_lowpass_hz,
        },
    );
    let padded_spans = depth
        .map(bit_depth::BitDepthCheck::finish_with_spans)
        .map_or_default(|(_, spans)| spans);

    let fft_n = spectrum::fft_len(sample_rate);
    let offset_db = spectrogram::level_offset_db(fft_n);
    let calibrate = |v: f32| (v + offset_db).clamp(SPECTROGRAM_BOTTOM_DB, SPECTROGRAM_TOP_DB);
    let mean_db = summary
        .reduced(FORENSICS_PROFILE_POINTS)
        .into_iter()
        .map(calibrate)
        .collect();
    let hold_db = summary
        .reduced_hold(FORENSICS_PROFILE_POINTS)
        .into_iter()
        .map(calibrate)
        .collect();

    let (expected_cutoff_hz, expected_cutoff_label) =
        match verdict::expected_ceiling(info.format, sample_rate, bitrate_kbps, lame_lowpass_hz) {
            Some((hz, label)) => (Some(hz), Some(label)),
            None => (None, None),
        };

    let wall = judgement.features.wall.map(|w| ForensicWall {
        kind: match w.kind {
            verdict::WallKind::Hard => WallShape::Hard,
            verdict::WallKind::Soft => WallShape::Soft,
        },
        cutoff_hz: w.cutoff_hz,
        shelf_end_hz: w.shelf_end_hz,
        drop_db: w.drop_db,
        steepness_db_per_oct: w.steepness_db_per_oct,
        floor_spread_db: w.floor_spread_db,
        hold_gap_db: w.hold_gap_db,
        sporadic_content_to_hz: w.sporadic_content_to_hz,
    });
    let opus_edge = judgement.features.opus_edge.map(|e| ForensicOpusEdge {
        edge_hz: e.edge_hz,
        step_db: e.step_db,
        floor_spread_db: e.floor_spread_db,
    });
    let frame_grid = match (&frame_grid_check, frame_grid_check.found()) {
        (frame_grid::FrameGridCheck::Searched { segments, .. }, Some(g)) => {
            Some(ForensicFrameGrid {
                codec: g.codec.name().to_string(),
                hits: g.hits,
                segments: *segments,
                hit_times_sec: g.hit_times_sec.clone(),
                zero_share: g.zero_share,
                control_share: g.control_share,
                resampled_to_hz: g.resampled_to_hz,
            })
        }
        _ => None,
    };

    #[allow(clippy::cast_possible_truncation)]
    let duration_sec = duration_secs as f32;

    Ok((
        TrackForensics {
            sample_rate_hz: sample_rate,
            nyquist_hz: sample_rate as f32 / 2.0,
            duration_sec,
            expected_cutoff_hz,
            expected_cutoff_label,
            wall,
            opus_edge,
            content_edge_hz: judgement.features.content_edge_hz,
            mean_db,
            hold_db,
            frame_grid,
            padded_spans,
            model_windows: Vec::new(),
            lame_lowpass_hz,
        },
        info.format,
    ))
}

/// Decodes `path` to mono PCM (with optional ffmpeg fallback) and renders a
/// spectrogram PNG in parallel without running spectral forensics, loudness,
/// frame-grid, or model scoring. Use when a track already has a stored quality
/// report.
pub fn render_spectrogram(
    path: &Path,
    options: &SpectrogramOptions,
    fallback: Option<&Ffmpeg>,
) -> Result<(), AudioError> {
    let first = guarded(path, || {
        let (mono, sample_rate) =
            decode_mono_source(path, Source::Symphonia(Decoder::open(path)?))?;
        spectrogram::render_mono_spectrogram(&mono, sample_rate, options)
    });
    let (Err(_), Some(ffmpeg)) = (&first, fallback) else {
        return first;
    };
    guarded(path, || {
        let (mono, sample_rate) = decode_mono_source(path, Source::ffmpeg(ffmpeg, path)?)?;
        spectrogram::render_mono_spectrogram(&mono, sample_rate, options)
    })
    .map_err(|_| first.expect_err("checked above"))
}

fn decode_mono_source(path: &Path, mut decoder: Source) -> Result<(Vec<f32>, u32), AudioError> {
    let mut sample_rate = decoder.info().sample_rate_hz;
    let hint = decoder
        .info()
        .frames_hint
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
        .min(48_000 * 60 * 30);
    let mut mono = Vec::with_capacity(hint);

    while let Some(block) = decoder.next_block()? {
        if sample_rate == 0 {
            sample_rate = block.sample_rate;
        }
        let channels = block.channels;
        match channels {
            1 => mono.extend_from_slice(block.samples),
            2 => {
                let (pairs, _) = block.samples.as_chunks::<2>();
                mono.reserve(pairs.len());
                for &[l, r] in pairs {
                    mono.push(f32::midpoint(l, r));
                }
            }
            n if n > 2 => {
                let scale = 1.0 / n as f32;
                mono.reserve(block.samples.len() / n);
                for frame in block.samples.chunks_exact(n) {
                    mono.push(frame.iter().sum::<f32>() * scale);
                }
            }
            _ => {}
        }
    }

    let frames = decoder.decoded_frames();
    if !decoder.decoded_by_ffmpeg() {
        check_full_length(path, decoder.info(), frames)?;
    }
    if frames == 0 {
        return Err(AudioError::Decode {
            path: path.to_path_buf(),
            message: "no audio frames decoded".into(),
        });
    }
    if sample_rate == 0 {
        return Err(AudioError::Decode {
            path: path.to_path_buf(),
            message: "unknown sample rate".into(),
        });
    }
    Ok((mono, sample_rate))
}

fn analyze_spectrum(path: &Path, options: &AnalysisOptions) -> Result<Analysis, AudioError> {
    let first = guarded(path, || {
        analyze_source(path, options, Source::Symphonia(Decoder::open(path)?))
    });
    let (Err(symphonia_error), Some(ffmpeg)) = (&first, &options.fallback) else {
        return first;
    };
    guarded(path, || {
        let mut analysis = analyze_source(path, options, Source::ffmpeg(ffmpeg, path)?)?;
        if let Some(reason) = analysis.report.reason.as_mut() {
            reason.push_str(&format!(
                " Decoded with ffmpeg because Symphonia couldn't: {symphonia_error}."
            ));
        }
        Ok(analysis)
    })
    .map_err(|_| first.expect_err("checked above"))
}

fn guarded<T>(path: &Path, work: impl FnOnce() -> Result<T, AudioError>) -> Result<T, AudioError> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".into());
        Err(AudioError::Panicked {
            path: path.to_path_buf(),
            message,
        })
    })
}

/// A report recording that analysis failed, so the batch moves on and the
/// track isn't retried until the analyzer changes.
pub fn unchecked_report(reason: impl Into<String>) -> QualityReport {
    QualityReport {
        verdict: QualityVerdict::Unchecked,
        cutoff_hz: None,
        confidence: None,
        reason: Some(reason.into()),
        analyzer_version: ANALYZER_VERSION,
        analyzed_at: now_millis(),
        review: ReviewStatus::Unreviewed,
        reviewed_at: None,
        spectral_verdict: None,
        spectral_confidence: None,
        model: None,
    }
}

fn analyze_source(
    path: &Path,
    options: &AnalysisOptions,
    mut decoder: Source,
) -> Result<Analysis, AudioError> {
    let mut sample_rate = decoder.info().sample_rate_hz;
    let declared_bits = decoder.info().bits_per_sample;
    let format = decoder.info().format;

    let mut welch = None;
    let mut image = None;
    let mut waveform = waveform::WaveformBuilder::new();
    let mut peaks: Vec<f32> = Vec::new();
    let mut runs: Vec<u32> = Vec::new();
    let mut clipped_runs = 0_u64;
    let mut mono = Vec::new();
    let mut meter: Option<ebur128::EbuR128> = None;
    let mut true_peak: Option<true_peak::TruePeak> = None;
    let mut frames_seen = 0_u64;
    let mut first_sound: Option<u64> = None;
    let mut grid: Option<frame_grid::GridCapture> = None;
    let mut key_analyzer: Option<key::KeyAnalyzer> = None;
    let mut depth: Option<bit_depth::BitDepthCheck> = None;

    while let Some(block) = decoder.next_block()? {
        let channels = block.channels;
        if peaks.len() < channels {
            peaks.resize(channels, 0.0);
            runs.resize(channels, 0);
        }
        if welch.is_none() {
            if sample_rate == 0 {
                sample_rate = block.sample_rate;
            }
            if sample_rate == 0 {
                return Err(AudioError::Decode {
                    path: path.to_path_buf(),
                    message: "unknown sample rate".into(),
                });
            }
            let w = spectrum::Welch::new(sample_rate);
            image = options
                .spectrogram
                .clone()
                .map(|o| spectrogram::SpectrogramBuilder::new(o, w.bins(), w.bin_hz()));
            welch = Some(w);
            grid = should_capture_grid(format, sample_rate)
                .then(|| frame_grid::GridCapture::for_rate(sample_rate));
            if options.key {
                key_analyzer = key::KeyAnalyzer::new(sample_rate);
            }
            depth = bit_depth::BitDepthCheck::new(declared_bits, sample_rate, channels);
            if !options.skip_loudness {
                // True and sample peak come from `true_peak` and `peaks`,
                // which match ebur128's values at a fraction of the cost.
                meter = ebur128::EbuR128::new(
                    u32::try_from(channels).unwrap_or(2),
                    sample_rate,
                    ebur128::Mode::I | ebur128::Mode::LRA,
                )
                .ok();
                true_peak = meter
                    .is_some()
                    .then(|| true_peak::TruePeak::new(sample_rate, channels));
            }
        }
        if let (Some(m), Some(tp)) = (meter.as_mut(), true_peak.as_mut()) {
            // A channel-count change mid-stream (rare, broken files) stops
            // the meter rather than mixing layouts.
            if m.channels() as usize == channels && tp.channels() == channels {
                let _ = m.add_frames_f32(block.samples);
                tp.push(block.samples);
            } else {
                meter = None;
                true_peak = None;
            }
        }
        if first_sound.is_none()
            && let Some(at) = block.samples.iter().position(|s| s.abs() > SILENCE_LEVEL)
        {
            first_sound = Some(frames_seen + (at / channels) as u64);
        }
        frames_seen += (block.samples.len() / channels) as u64;
        if let Some(check) = depth.as_mut() {
            check.push(block.samples);
        }

        mono.clear();
        let samples = block.samples;
        let scale = 1.0 / channels as f32;
        for frame in samples.chunks_exact(channels) {
            let mut sum = 0.0;
            let mut min = f32::INFINITY;
            let mut max = f32::NEG_INFINITY;
            for (ch, &sample) in frame.iter().enumerate() {
                sum += sample;
                min = min.min(sample);
                max = max.max(sample);
                let magnitude = sample.abs();
                if magnitude > peaks[ch] {
                    peaks[ch] = magnitude;
                }
                if magnitude >= CLIP_LEVEL {
                    runs[ch] += 1;
                    if runs[ch] == CLIP_RUN {
                        clipped_runs += 1;
                    }
                } else {
                    runs[ch] = 0;
                }
            }
            waveform.push(min, max);
            mono.push(sum * scale);
        }
        if let Some(capture) = grid.as_mut() {
            capture.push(&mono);
        }
        if let Some(analyzer) = key_analyzer.as_mut() {
            analyzer.push(&mono);
        }
        if let Some(w) = welch.as_mut() {
            match image.as_mut() {
                Some(img) => w.push(&mono, &mut |power| img.push(power)),
                None => w.push(&mono, &mut |_| {}),
            }
        }
    }

    let frames = decoder.decoded_frames();
    if !decoder.decoded_by_ffmpeg() {
        check_full_length(path, decoder.info(), frames)?;
    }
    if frames == 0 {
        return Err(AudioError::Decode {
            path: path.to_path_buf(),
            message: "no audio frames decoded".into(),
        });
    }
    let welch = welch.unwrap_or_else(|| spectrum::Welch::new(sample_rate.max(1)));
    let summary = welch.finish();
    if let Some(img) = image {
        img.finish()?;
    }

    let duration_secs = frames as f64 / f64::from(sample_rate);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "duration is a small positive value"
    )]
    let (bitrate_kbps, duration_ms) = (
        decoder.bitrate_kbps(duration_secs),
        (duration_secs * 1000.0).round() as u64,
    );
    let info = decoder.info().clone();
    let lame_lowpass_hz = (info.format == overtone_model::AudioFormat::Mp3)
        .then(|| lame_header::read(path).and_then(|h| h.lowpass_hz))
        .flatten();
    let frame_grid = finish_grid(grid, info.format, sample_rate, bitrate_kbps);
    let judgement = verdict::judge(
        &summary,
        &verdict::Context {
            format: info.format,
            sample_rate,
            bitrate_kbps,
            frame_grid,
            lame_lowpass_hz,
        },
    );

    let bit_depth = depth.and_then(bit_depth::BitDepthCheck::finish);
    let reason = match bit_depth {
        Some(finding) => format!("{}. {}", judgement.reason, finding.describe()),
        None => judgement.reason,
    };

    let loudness = loudness_report(
        meter.as_ref().zip(true_peak.as_ref()),
        &peaks,
        clipped_runs,
        first_sound,
        frames,
        sample_rate,
    );
    Ok(Analysis {
        report: QualityReport {
            verdict: judgement.verdict,
            cutoff_hz: judgement.cutoff_hz,
            confidence: judgement.confidence,
            reason: Some(reason),
            analyzer_version: ANALYZER_VERSION,
            analyzed_at: now_millis(),
            review: ReviewStatus::Unreviewed,
            reviewed_at: None,
            spectral_verdict: Some(judgement.verdict),
            spectral_confidence: judgement.confidence,
            model: None,
        },
        features: judgement.features,
        spectrum_summary: summary.reduced(SPECTRUM_SUMMARY_POINTS),
        stream: info,
        waveform: waveform.finish(),
        duration_ms,
        sample_rate_hz: sample_rate,
        channel_peaks: peaks,
        clipped_runs,
        skipped_packets: decoder.skipped_packets(),
        decoded_by_ffmpeg: decoder.decoded_by_ffmpeg(),
        bit_depth,
        loudness,
        key: options
            .key
            .then(|| key_analyzer.and_then(key::KeyAnalyzer::finish)),
        #[cfg(feature = "bench-records")]
        summary,
    })
}

/// Whether this stream can use frame-grid search: lossless up to 96 kHz
/// (88.2/96 kHz are downsampled to 44.1/48 kHz) or MP3/AAC up to 48 kHz
/// (searched cross-codec when the measured bitrate is 224 kbps or higher).
fn should_capture_grid(format: overtone_model::AudioFormat, sample_rate: u32) -> bool {
    match format {
        overtone_model::AudioFormat::Mp3 | overtone_model::AudioFormat::Aac => {
            sample_rate <= frame_grid::MAX_NATIVE_RATE_HZ
        }
        overtone_model::AudioFormat::Opus | overtone_model::AudioFormat::Vorbis => false,
        _ => sample_rate <= frame_grid::MAX_SAMPLE_RATE_HZ,
    }
}

fn finish_grid(
    grid: Option<frame_grid::GridCapture>,
    format: overtone_model::AudioFormat,
    sample_rate: u32,
    bitrate_kbps: Option<u32>,
) -> frame_grid::FrameGridCheck {
    let Some(capture) = grid else {
        return frame_grid::FrameGridCheck::NotRun;
    };
    match format {
        overtone_model::AudioFormat::Mp3 | overtone_model::AudioFormat::Aac => {
            capture.finish_lossy(format, sample_rate, bitrate_kbps)
        }
        overtone_model::AudioFormat::Opus | overtone_model::AudioFormat::Vorbis => {
            frame_grid::FrameGridCheck::NotRun
        }
        _ if sample_rate <= frame_grid::MAX_SAMPLE_RATE_HZ => capture.finish(sample_rate),
        _ => frame_grid::FrameGridCheck::NotRun,
    }
}

fn to_db(linear: f64) -> Option<f64> {
    (linear > 0.0).then(|| 20.0 * linear.log10())
}

fn loudness_report(
    meter: Option<(&ebur128::EbuR128, &true_peak::TruePeak)>,
    sample_peaks: &[f32],
    clipped_runs: u64,
    first_sound: Option<u64>,
    frames: u64,
    sample_rate: u32,
) -> LoudnessReport {
    let finite = |v: f64| v.is_finite().then_some(v);
    let peak = |values: &[f64]| {
        values
            .iter()
            .copied()
            .fold(None, |acc: Option<f64>, v| {
                Some(acc.map_or(v, |a| a.max(v)))
            })
            .and_then(to_db)
    };
    let true_peak = meter.and_then(|(_, tp)| peak(&tp.finish(sample_peaks)));
    let sample_peak = meter.and_then(|_| {
        peak(
            &sample_peaks
                .iter()
                .map(|&p| f64::from(p))
                .collect::<Vec<_>>(),
        )
    });
    let meter = meter.map(|(m, _)| m);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a frame count in milliseconds"
    )]
    let leading_silence_ms = (first_sound.unwrap_or(frames) as f64 * 1000.0
        / f64::from(sample_rate.max(1)))
    .round() as u64;
    LoudnessReport {
        integrated_lufs: meter
            .and_then(|m| m.loudness_global().ok())
            .and_then(finite),
        loudness_range_lu: meter.and_then(|m| m.loudness_range().ok()).and_then(finite),
        true_peak_dbtp: true_peak,
        sample_peak_dbfs: sample_peak,
        clipped_runs,
        leading_silence_ms,
    }
}

/// HE-AAC with backward-compatible signalling (Apple's encoder writes it)
/// declares the full rate, so Symphonia decodes only the half-rate core:
/// half the frames, and a spectrum that stops near a quarter of the sample
/// rate. Catch it from the frame count so it falls back to ffmpeg instead
/// of producing a false verdict.
fn check_full_length(path: &Path, info: &StreamInfo, frames: u64) -> Result<(), AudioError> {
    let Some(hint) = info.frames_hint.filter(|h| *h > 0) else {
        return Ok(());
    };
    let ratio = frames as f64 / hint as f64;
    if info.format == overtone_model::AudioFormat::Aac && (0.4..0.6).contains(&ratio) {
        return Err(AudioError::UnsupportedCodec {
            path: path.to_path_buf(),
            reason: "the AAC stream decoded to half its declared length, so it is HE-AAC, \
                     which the decoder can't reproduce yet"
                .into(),
        });
    }
    Ok(())
}

fn now_millis() -> UnixMillis {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX)
}
