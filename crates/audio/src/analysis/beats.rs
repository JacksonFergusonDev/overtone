//! AI beat/downbeat tracking with `Beat This!` (`beat-this` + `rten` pure-Rust
//! ARM NEON runtime) paired with hybrid DSP long-form structural segmentation
//! (phrase boundaries, intros, buildups, drops, breakdowns, and outros).

use std::f32::consts::PI;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use beat_this::{BeatThis, RtenRuntime};
use overtone_model::{BeatStructure, SectionKind, TrackSection};
use realfft::RealFftPlanner;

use super::decode::Decoder;
use super::source::Source;
use crate::AudioError;

/// One `Beat This!` model file, pinned to a commit of `danigb/beat-this-rs`
/// and checked against its BLAKE3 hash before it is used.
struct ModelFile {
    name: &'static str,
    blake3: &'static str,
}

/// Commit of `danigb/beat-this-rs` the models are downloaded from. Updating
/// it means updating both hashes below.
const MODEL_COMMIT: &str = "1ae768e78f1ad83b0ed3886241dc29ffde853c40";
const MEL_MODEL: ModelFile = ModelFile {
    name: "mel_spectrogram.onnx",
    blake3: "78bac7ec06a965e06798b5d0c9e131e40bb055ba90f1a071fb7c51ca7badd1bf",
};
const BEAT_MODEL: ModelFile = ModelFile {
    name: "beat_this_small.onnx",
    blake3: "b3a96b969e9d46bab8d2964cc3f4498188c54ccacd24bf5a3892a68fcf3a9bef",
};
/// Longest a model download may take before it is abandoned.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// `model_used` for the placeholder grid used when the models are unavailable.
pub const DSP_FALLBACK_MODEL: &str = "dsp_fallback";

/// Serializes model checks and downloads, so concurrent analyses never
/// write the same file at once.
static MODEL_LOCK: Mutex<()> = Mutex::new(());

/// Whether `structure` came from the `Beat This!` model rather than the DSP
/// placeholder grid, and so is worth caching.
pub fn is_model_result(structure: &BeatStructure) -> bool {
    structure.model_used != DSP_FALLBACK_MODEL
}

/// Feature frame hop for structural segmentation (seconds).
const FEATURE_HOP_SEC: f32 = 0.25;
const FEATURE_FFT_SIZE: usize = 2048;

/// Coarse spectral/energy frame collected during the single decode pass.
#[derive(Debug, Clone, Copy)]
struct CoarseFrame {
    time_sec: f32,
    rms: f32,
    sub_bass: f32,
    high_ratio: f32,
}

/// Ensures the MIT-licensed `Beat This!` small ONNX models exist in `model_dir`,
/// downloading them on first use. A file whose hash doesn't match the pinned
/// one, such as a partial or corrupted copy, is downloaded again.
pub fn ensure_models(model_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    let _guard = MODEL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fs::create_dir_all(model_dir)
        .map_err(|err| format!("failed to create model cache dir: {err}"))?;
    let mel_path = ensure_model(model_dir, &MEL_MODEL)?;
    let beat_path = ensure_model(model_dir, &BEAT_MODEL)?;
    Ok((mel_path, beat_path))
}

fn ensure_model(model_dir: &Path, model: &ModelFile) -> Result<PathBuf, String> {
    let path = model_dir.join(model.name);
    let cached = fs::read(&path).ok();
    if cached.is_some_and(|bytes| blake3::hash(&bytes).to_hex().as_str() == model.blake3) {
        return Ok(path);
    }
    let url = format!(
        "https://raw.githubusercontent.com/danigb/beat-this-rs/{MODEL_COMMIT}/models/{}",
        model.name
    );
    download_verified(&url, model.blake3, &path)?;
    Ok(path)
}

/// Downloads `url` to a temporary file, checks its BLAKE3 hash, and only
/// then renames it to `dest`.
fn download_verified(url: &str, blake3_hex: &str, dest: &Path) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .build()
        .into();
    let response = agent
        .get(url)
        .call()
        .map_err(|err| format!("failed to download {url}: {err}"))?;
    let mut reader = response.into_body().into_reader();
    let tmp = dest.with_extension(format!("onnx.{}.part", std::process::id()));
    let result = (|| {
        let mut file = fs::File::create(&tmp)
            .map_err(|err| format!("failed to create {}: {err}", tmp.display()))?;
        let mut hasher = blake3::Hasher::new();
        let mut chunk = vec![0_u8; 64 * 1024];
        loop {
            let n = reader
                .read(&mut chunk)
                .map_err(|err| format!("failed to download {url}: {err}"))?;
            if n == 0 {
                break;
            }
            hasher.update(&chunk[..n]);
            file.write_all(&chunk[..n])
                .map_err(|err| format!("failed to write {}: {err}", tmp.display()))?;
        }
        file.sync_all()
            .map_err(|err| format!("failed to flush {}: {err}", tmp.display()))?;
        let actual = hasher.finalize().to_hex();
        if actual.as_str() != blake3_hex {
            return Err(format!("downloaded {url} doesn't match its pinned hash"));
        }
        fs::rename(&tmp, dest)
            .map_err(|err| format!("failed to move {} into place: {err}", tmp.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Runs `Beat This!` + hybrid DSP structural analysis on `path`.
///
/// Decodes the audio once, streaming mono chunks into `Beat This!` while
/// extracting 4 Hz multiband energy/brightness envelopes for bar-aligned
/// structural segmentation. If model download/inference fails (e.g. offline
/// before models are cached), falls back to a pure-Rust DSP beat estimator.
pub fn analyze_beat_structure(path: &Path, model_dir: &Path) -> Result<BeatStructure, AudioError> {
    let mut source = match Decoder::open(path) {
        Ok(d) => Source::Symphonia(d),
        Err(AudioError::UnsupportedCodec { .. }) => {
            let ffmpeg = overtone_ffmpeg::Ffmpeg::locate().map_err(|err| AudioError::Decode {
                path: path.to_path_buf(),
                message: err.to_string(),
            })?;
            Source::ffmpeg(&ffmpeg, path)?
        }
        Err(err) => return Err(err),
    };

    let sample_rate = source.info().sample_rate_hz.max(1);

    // Prepare Beat This! (or fall back to DSP if offline/unavailable).
    let mut beat_this = ensure_models(model_dir)
        .ok()
        .and_then(|(mel, beat)| BeatThis::new(&RtenRuntime, &mel, &beat).ok());
    let mut beat_stream = beat_this
        .as_mut()
        .and_then(|bt| bt.stream(sample_rate).ok());

    let mut feature_extractor = CoarseFeatureExtractor::new(sample_rate);
    let mut mono_buf = Vec::with_capacity(8192);
    let mut total_frames: u64 = 0;

    while let Some(block) = source.next_block()? {
        let ch = block.channels.max(1);
        let frames = block.samples.len() / ch;
        total_frames += frames as u64;

        mono_buf.clear();
        mono_buf.reserve(frames);
        if ch == 1 {
            mono_buf.extend_from_slice(&block.samples[..frames]);
        } else {
            let inv_ch = 1.0 / (ch as f32);
            for frame in block.samples.chunks_exact(ch) {
                let sum: f32 = frame.iter().copied().sum();
                mono_buf.push(sum * inv_ch);
            }
        }

        feature_extractor.push(&mono_buf);
        if let Some(stream) = beat_stream.as_mut()
            && stream.push(&mono_buf).is_err()
        {
            beat_stream = None;
        }
    }

    let duration_sec = (total_frames as f32) / (sample_rate as f32);
    let coarse = feature_extractor.finish();

    let (beats, downbeats, model_used) = if let Some(stream) = beat_stream {
        if let Ok(analysis) = stream.finish() {
            (
                analysis.beats,
                analysis.downbeats,
                "beat_this_small".to_string(),
            )
        } else {
            let (b, db) = dsp_fallback_beats(&coarse, duration_sec);
            (b, db, DSP_FALLBACK_MODEL.to_string())
        }
    } else {
        let (b, db) = dsp_fallback_beats(&coarse, duration_sec);
        (b, db, DSP_FALLBACK_MODEL.to_string())
    };

    let bpm = estimate_bpm(&beats);
    let (phrase_boundaries, sections) =
        segment_structure(&coarse, &beats, &downbeats, duration_sec);

    Ok(BeatStructure {
        bpm,
        beats,
        downbeats,
        phrase_boundaries,
        sections,
        duration_sec,
        model_used,
    })
}

/// Tempo from beat times: 60 over the mean of the intervals within 10% of
/// the median interval, folded into 70-190 BPM.
///
/// Beat This! places beats on a 20 ms grid, so a single interval (such as
/// the median) snaps 128 BPM to 125.0 or 130.4. Averaging the intervals
/// near the median cancels that quantization while still ignoring missed
/// or doubled beats. Measured against Serato on `local/`, this is within
/// 0.5 BPM on 80% of tracks against 11% for the median alone
/// (`engineering/decisions/key-and-bpm.md`).
pub fn estimate_bpm(beats: &[f32]) -> f32 {
    if beats.len() < 2 {
        return 0.0;
    }
    let mut intervals: Vec<f32> = beats
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|&dt| dt > 0.2 && dt < 1.5)
        .collect();
    if intervals.is_empty() {
        return 0.0;
    }
    intervals.sort_by(f32::total_cmp);
    let median_dt = intervals[intervals.len() / 2];
    if median_dt <= 0.0 {
        return 0.0;
    }
    let near: Vec<f32> = intervals
        .iter()
        .copied()
        .filter(|dt| (dt - median_dt).abs() <= 0.1 * median_dt)
        .collect();
    let mean_dt = near.iter().sum::<f32>() / near.len() as f32;
    let mut bpm = 60.0 / mean_dt;
    while bpm < 70.0 {
        bpm *= 2.0;
    }
    while bpm > 190.0 {
        bpm *= 0.5;
    }
    (bpm * 10.0).round() / 10.0
}

/// Simple pure-Rust fallback beat grid if `Beat This!` models are unavailable offline.
fn dsp_fallback_beats(coarse: &[CoarseFrame], duration_sec: f32) -> (Vec<f32>, Vec<f32>) {
    if duration_sec <= 1.0 || coarse.is_empty() {
        return (Vec::new(), Vec::new());
    }
    // Default to 124 BPM grid anchored to the first strong sub-bass transient.
    let first_kick = coarse
        .iter()
        .find(|f| f.sub_bass > 0.35)
        .map_or(0.0, |f| f.time_sec);
    let step = 60.0 / 124.0;
    let mut beats = Vec::new();
    let mut downbeats = Vec::new();
    let mut t = first_kick;
    let mut i = 0_usize;
    while t < duration_sec {
        beats.push(t);
        if i.is_multiple_of(4) {
            downbeats.push(t);
        }
        t += step;
        i += 1;
    }
    (beats, downbeats)
}

struct RawSection {
    start_sec: f32,
    end_sec: f32,
    energy: f32,
    sub_bass: f32,
    slope: f32,
}

/// Bar-aligned hybrid DSP structural segmentation using a Foote checkerboard
/// novelty curve over a bar-synchronous Self-Similarity Matrix plus multiband
/// energy & sub-bass heuristics tailored for club/DJ tracks.
fn segment_structure(
    coarse: &[CoarseFrame],
    beats: &[f32],
    downbeats: &[f32],
    duration_sec: f32,
) -> (Vec<f32>, Vec<TrackSection>) {
    if coarse.is_empty() || duration_sec <= 1.0 {
        return (Vec::new(), Vec::new());
    }

    // Build bar anchors from downbeats (or every 4 beats, or every 2 seconds).
    let mut bars: Vec<f32> = if downbeats.len() >= 4 {
        downbeats.to_vec()
    } else if beats.len() >= 8 {
        beats.iter().step_by(4).copied().collect()
    } else {
        let mut b = Vec::new();
        let mut t = 0.0_f32;
        while t < duration_sec {
            b.push(t);
            t += 2.0;
        }
        b
    };
    if bars.first().is_none_or(|&t| t > 0.5) {
        bars.insert(0, 0.0);
    }

    // Aggregate normalized [rms, sub_bass, high_ratio] per bar.
    let max_rms = coarse.iter().map(|f| f.rms).fold(1e-5_f32, f32::max);
    let max_sub = coarse.iter().map(|f| f.sub_bass).fold(1e-5_f32, f32::max);

    let bar_features: Vec<[f32; 3]> = bars
        .iter()
        .enumerate()
        .map(|(i, &start)| {
            let end = bars.get(i + 1).copied().unwrap_or(duration_sec);
            let mut sum = [0.0_f32; 3];
            let mut cnt = 0.0_f32;
            for f in coarse {
                if f.time_sec >= start && f.time_sec < end {
                    sum[0] += f.rms / max_rms;
                    sum[1] += f.sub_bass / max_sub;
                    sum[2] += f.high_ratio;
                    cnt += 1.0;
                }
            }
            if cnt > 0.0 {
                [sum[0] / cnt, sum[1] / cnt, sum[2] / cnt]
            } else {
                [0.0, 0.0, 0.0]
            }
        })
        .collect();

    let n = bar_features.len();
    if n < 8 {
        let avg_e = bar_features.iter().map(|f| f[0]).sum::<f32>() / (n.max(1) as f32);
        return (
            vec![0.0],
            vec![TrackSection {
                start_sec: 0.0,
                end_sec: duration_sec,
                kind: SectionKind::Verse,
                energy: avg_e.clamp(0.0, 1.0),
            }],
        );
    }

    // Compute Foote checkerboard novelty along the bar sequence (half-width = 4 bars).
    let half = 4_usize;
    let mut novelty = vec![0.0_f32; n];
    for i in half..n.saturating_sub(half) {
        let mut same = 0.0_f32;
        let mut cross = 0.0_f32;
        for a in 0..half {
            for b in 0..half {
                same += cosine_sim(bar_features[i - half + a], bar_features[i - half + b]);
                same += cosine_sim(bar_features[i + a], bar_features[i + b]);
                cross += cosine_sim(bar_features[i - half + a], bar_features[i + b]);
            }
        }
        // Also weight direct energy jump so drops/breakdowns pop strongly.
        let prev_e: f32 = (0..half)
            .map(|k| bar_features[i - half + k][0])
            .sum::<f32>()
            / (half as f32);
        let next_e: f32 = (0..half).map(|k| bar_features[i + k][0]).sum::<f32>() / (half as f32);
        let prev_sub: f32 = (0..half)
            .map(|k| bar_features[i - half + k][1])
            .sum::<f32>()
            / (half as f32);
        let next_sub: f32 = (0..half).map(|k| bar_features[i + k][1]).sum::<f32>() / (half as f32);
        let ssm_nov = ((same - 2.0 * cross) / ((half * half) as f32)).max(0.0);
        novelty[i] = ssm_nov + (next_e - prev_e).abs() * 1.4 + (next_sub - prev_sub).abs() * 1.2;
    }

    // Pick local peaks spaced at least 8 bars apart as phrase/section boundaries.
    let min_gap = 8_usize;
    let mean_nov = novelty.iter().sum::<f32>() / (n as f32);
    let threshold = mean_nov * 1.15;

    let mut boundary_bars = vec![0_usize];
    let mut i = min_gap;
    while i < n.saturating_sub(4) {
        let is_peak =
            novelty[i] >= threshold && novelty[i] >= novelty[i - 1] && novelty[i] >= novelty[i + 1];
        if is_peak {
            // Snap to nearest multiple of 4 bars if close, for clean DJ phrasing.
            let last = *boundary_bars.last().unwrap_or(&0);
            if i - last >= min_gap {
                boundary_bars.push(i);
                i += min_gap;
                continue;
            }
        }
        i += 1;
    }

    let phrase_boundaries: Vec<f32> = boundary_bars.iter().map(|&idx| bars[idx]).collect();

    // Compute per-section stats and classify.
    let mut raw_sections = Vec::with_capacity(boundary_bars.len());
    for (s_idx, &b_start) in boundary_bars.iter().enumerate() {
        let b_end = boundary_bars.get(s_idx + 1).copied().unwrap_or(n);
        let slice = &bar_features[b_start..b_end.max(b_start + 1)];
        let len = slice.len() as f32;
        let energy = slice.iter().map(|f| f[0]).sum::<f32>() / len;
        let sub_bass = slice.iter().map(|f| f[1]).sum::<f32>() / len;
        let mid = slice.len() / 2;
        let slope = if mid > 0 {
            let first_h =
                slice[..mid].iter().map(|f| f[0] + f[2] * 0.5).sum::<f32>() / (mid as f32);
            let second_h = slice[mid..].iter().map(|f| f[0] + f[2] * 0.5).sum::<f32>()
                / ((slice.len() - mid) as f32);
            second_h - first_h
        } else {
            0.0
        };
        let start_sec = bars[b_start];
        let end_sec = boundary_bars
            .get(s_idx + 1)
            .map_or(duration_sec, |&idx| bars[idx]);
        raw_sections.push(RawSection {
            start_sec,
            end_sec,
            energy,
            sub_bass,
            slope,
        });
    }

    let median_energy = {
        let mut es: Vec<f32> = raw_sections.iter().map(|s| s.energy).collect();
        es.sort_by(f32::total_cmp);
        es[es.len() / 2]
    };

    let total_sec_count = raw_sections.len();
    let mut sections = Vec::with_capacity(total_sec_count);
    for (idx, sec) in raw_sections.iter().enumerate() {
        let next_is_high = raw_sections
            .get(idx + 1)
            .is_some_and(|next| next.energy > median_energy * 1.1 && next.sub_bass > 0.45);
        let kind =
            if idx == 0 && sec.energy < median_energy * 0.95 && sec.start_sec < duration_sec * 0.15
            {
                SectionKind::Intro
            } else if idx + 1 == total_sec_count
                && sec.energy < median_energy * 0.95
                && sec.start_sec > duration_sec * 0.72
            {
                SectionKind::Outro
            } else if sec.energy >= median_energy * 1.08 && sec.sub_bass >= 0.45 {
                SectionKind::Drop
            } else if next_is_high && (sec.slope > 0.04 || sec.energy < median_energy) {
                SectionKind::Buildup
            } else if sec.sub_bass < 0.32 || sec.energy < median_energy * 0.82 {
                SectionKind::Breakdown
            } else {
                SectionKind::Verse
            };
        sections.push(TrackSection {
            start_sec: sec.start_sec,
            end_sec: sec.end_sec,
            kind,
            energy: sec.energy.clamp(0.0, 1.0),
        });
    }

    (phrase_boundaries, sections)
}

fn cosine_sim(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let na = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    let nb = (b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).sqrt();
    if na > 1e-6 && nb > 1e-6 {
        dot / (na * nb)
    } else {
        1.0
    }
}

struct CoarseFeatureExtractor {
    sample_rate: u32,
    hop_samples: usize,
    buf: Vec<f32>,
    frames: Vec<CoarseFrame>,
    frame_index: usize,
    fft: std::sync::Arc<dyn realfft::RealToComplex<f32>>,
    window: Vec<f32>,
    fft_in: Vec<f32>,
    fft_out: Vec<realfft::num_complex::Complex<f32>>,
    fft_scratch: Vec<realfft::num_complex::Complex<f32>>,
}

impl CoarseFeatureExtractor {
    fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8_000);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let hop_samples = ((sr as f32) * FEATURE_HOP_SEC).round() as usize;
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FEATURE_FFT_SIZE);
        let fft_out = fft.make_output_vec();
        let fft_scratch = fft.make_scratch_vec();
        let denom = (FEATURE_FFT_SIZE - 1) as f32;
        let window = (0..FEATURE_FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * (i as f32) / denom).cos()))
            .collect();
        Self {
            sample_rate: sr,
            hop_samples: hop_samples.max(FEATURE_FFT_SIZE),
            buf: Vec::with_capacity(hop_samples * 2),
            frames: Vec::new(),
            frame_index: 0,
            fft,
            window,
            fft_in: vec![0.0; FEATURE_FFT_SIZE],
            fft_out,
            fft_scratch,
        }
    }

    fn push(&mut self, mono: &[f32]) {
        self.buf.extend_from_slice(mono);
        while self.buf.len() >= self.hop_samples {
            self.process_hop();
            self.buf.drain(..self.hop_samples);
        }
    }

    fn finish(mut self) -> Vec<CoarseFrame> {
        if self.buf.len() >= FEATURE_FFT_SIZE {
            self.process_hop();
        }
        self.frames
    }

    fn process_hop(&mut self) {
        let slice = &self.buf[..self.hop_samples.min(self.buf.len())];
        let rms = (slice.iter().map(|&s| s * s).sum::<f32>() / (slice.len().max(1) as f32)).sqrt();

        for i in 0..FEATURE_FFT_SIZE {
            let s = slice.get(i).copied().unwrap_or(0.0);
            self.fft_in[i] = s * self.window[i];
        }
        let mut sub_energy = 0.0_f32;
        let mut high_energy = 0.0_f32;
        let mut total_energy = 0.0_f32;

        if self
            .fft
            .process_with_scratch(&mut self.fft_in, &mut self.fft_out, &mut self.fft_scratch)
            .is_ok()
        {
            let bin_hz = (self.sample_rate as f32) / (FEATURE_FFT_SIZE as f32);
            for (bin, c) in self.fft_out.iter().enumerate() {
                let mag2 = c.re * c.re + c.im * c.im;
                let hz = (bin as f32) * bin_hz;
                total_energy += mag2;
                if (20.0..=120.0).contains(&hz) {
                    sub_energy += mag2;
                } else if hz >= 2_500.0 {
                    high_energy += mag2;
                }
            }
        }

        let sub_bass = sub_energy.sqrt();
        let high_ratio = if total_energy > 1e-9 {
            (high_energy / total_energy).sqrt().clamp(0.0, 1.0)
        } else {
            0.0
        };

        self.frames.push(CoarseFrame {
            time_sec: (self.frame_index as f32) * FEATURE_HOP_SEC,
            rms,
            sub_bass,
            high_ratio,
        });
        self.frame_index += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_model_results_are_worth_caching() {
        let mut structure = BeatStructure {
            bpm: 124.0,
            beats: Vec::new(),
            downbeats: Vec::new(),
            phrase_boundaries: Vec::new(),
            sections: Vec::new(),
            duration_sec: 0.0,
            model_used: DSP_FALLBACK_MODEL.to_owned(),
        };
        assert!(!is_model_result(&structure));
        structure.model_used = "beat_this_small".to_owned();
        assert!(is_model_result(&structure));
    }

    #[test]
    fn estimates_128_bpm_from_beats() {
        let step = 60.0 / 128.0;
        let beats: Vec<f32> = (0..64).map(|i| (i as f32) * step).collect();
        let bpm = estimate_bpm(&beats);
        assert!((bpm - 128.0).abs() < 0.2, "expected 128.0, got {bpm}");
    }

    #[test]
    fn estimates_128_bpm_from_beats_on_a_20ms_grid() {
        // Beat This! snaps beats to 20 ms frames: 128 BPM intervals become
        // a mix of 460 ms and 480 ms, so the median alone reads 125 or 130.4.
        let step = 60.0 / 128.0;
        let beats: Vec<f32> = (0..256)
            .map(|i| ((i as f32) * step / 0.02).round() * 0.02)
            .collect();
        let bpm = estimate_bpm(&beats);
        assert!((bpm - 128.0).abs() < 0.2, "expected 128.0, got {bpm}");
    }

    #[test]
    fn ignores_missed_and_doubled_beats() {
        let step = 60.0 / 174.0;
        let mut beats: Vec<f32> = (0..200).map(|i| (i as f32) * step).collect();
        beats.remove(50); // a missed beat: one double-length interval
        beats.insert(120, beats[119] + step / 2.0); // a doubled beat
        let bpm = estimate_bpm(&beats);
        assert!((bpm - 174.0).abs() < 0.2, "expected 174.0, got {bpm}");
    }

    #[test]
    fn segments_intro_drop_breakdown_outro() {
        // Synthetic 64-bar track (120 BPM => 2s/bar => 128s):
        // Bars 0-15: intro (low), 16-31: drop (high + sub), 32-47: breakdown (low sub), 48-63: outro (low).
        let mut coarse = Vec::new();
        for i in 0_usize..(128 * 4) {
            let t = (i as f32) * FEATURE_HOP_SEC;
            let bar = i / 8;
            let (rms, sub, high) = match bar {
                16..=31 => (0.95, 0.9, 0.5),
                32..=47 => (0.4, 0.08, 0.6),
                _ => (0.2, 0.1, 0.2),
            };
            coarse.push(CoarseFrame {
                time_sec: t,
                rms,
                sub_bass: sub,
                high_ratio: high,
            });
        }
        let downbeats: Vec<f32> = (0..64).map(|b| (b as f32) * 2.0).collect();
        let beats: Vec<f32> = (0..256).map(|b| (b as f32) * 0.5).collect();
        let (phrases, sections) = segment_structure(&coarse, &beats, &downbeats, 128.0);
        assert!(
            phrases.len() >= 3,
            "expected >=3 phrases, got {}",
            phrases.len()
        );
        assert!(
            sections.iter().any(|s| s.kind == SectionKind::Drop),
            "expected a Drop section in {sections:?}"
        );
    }
}
