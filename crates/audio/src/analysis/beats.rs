//! AI beat/downbeat tracking with `Beat This!` (`beat-this`) paired with
//! hybrid DSP long-form structural segmentation (phrase boundaries, intros,
//! buildups, drops, breakdowns, and outros).
//!
//! The mel front end always runs on `rten` (pure Rust, no learned weights)
//! from a copy embedded in the binary. The beat network runs on Core ML and
//! the Neural Engine on Apple silicon, and on `rten` elsewhere or when Core
//! ML fails; see [`BeatModel`].

use std::collections::HashMap;
use std::f32::consts::PI;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use beat_this::{BeatThis, Model, RtenRuntime, Runtime, Tensor};
use overtone_model::{BeatStructure, SectionKind, TrackSection};
use realfft::RealFftPlanner;

use super::decode::Decoder;
use super::source::Source;
use crate::AudioError;

/// Core ML build of the beat network, for Apple silicon. Intel Macs have no
/// Neural Engine and keep `rten`.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub mod coreml;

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
/// The mel front end, embedded so it is never downloaded. It is written to
/// the model folder because `rten` loads models from a path. Its SHA-256 is in
/// `models/SHA256SUMS`, and a test checks the BLAKE3 above against it.
const MEL_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/models/mel_spectrogram.onnx"
));
const BEAT_MODEL: ModelFile = ModelFile {
    name: "beat_this_small.onnx",
    blake3: "b3a96b969e9d46bab8d2964cc3f4498188c54ccacd24bf5a3892a68fcf3a9bef",
};
/// Longest a model download may take before it is abandoned.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// `model_used` for the placeholder grid used when the models are unavailable.
pub const DSP_FALLBACK_MODEL: &str = "dsp_fallback";
/// `model_used` when the beat network ran on `rten`.
pub const RTEN_MODEL: &str = "beat_this_small";
/// `model_used` when the beat network ran on Core ML. The two backends'
/// beats differ slightly (see `engineering/decisions/apple-on-device-ai.md`),
/// so results say which one made them.
pub const COREML_MODEL: &str = "beat_this_small_coreml";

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
/// Log-spaced spectral bands extracted from the 4 Hz FFT for structural
/// self-similarity (`engineering/spikes/music-analysis-alternatives/results.md`).
const SPECTRAL_BANDS: usize = 8;

/// Coarse spectral/energy frame collected during the single decode pass.
#[derive(Debug, Clone, Copy)]
struct CoarseFrame {
    time_sec: f32,
    rms: f32,
    sub_bass: f32,
    high_ratio: f32,
    bands: [f32; SPECTRAL_BANDS],
}

/// The beat network inside the app, if this build ships it. The Intel Mac app
/// (`app/src-tauri/tauri.intel.conf.json`) and the Linux app
/// (`app/src-tauri/tauri.linux-bundle.conf.json`) do.
fn bundled_beat_model() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    beat_models_beside(&exe)
        .into_iter()
        .find(|path| has_hash(path, &BEAT_MODEL))
}

/// Where a build of the app keeps its resources, relative to its executable.
fn beat_models_beside(exe: &Path) -> Vec<PathBuf> {
    let Some(dir) = exe.parent() else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    // A packaged app: `Contents/Resources` on macOS, and `usr/lib/Overtone` in
    // a Linux package or AppImage.
    if let Some(root) = dir.parent() {
        let resources = if cfg!(target_os = "macos") {
            "Resources/models"
        } else {
            "lib/Overtone/models"
        };
        paths.push(root.join(resources).join(BEAT_MODEL.name));
    }
    // An unpackaged build (`just dev-optimized`): tauri-build copies the
    // resources beside the binary in `target/release`.
    paths.push(dir.join("models").join(BEAT_MODEL.name));
    paths
}

/// Returns the app's own copy of the MIT-licensed `Beat This!` small ONNX beat
/// network, or ensures one exists in `model_dir`, downloading it on first use. A file whose hash doesn't match
/// the pinned one, such as a partial or corrupted copy, is downloaded again.
pub fn ensure_beat_model(model_dir: &Path) -> Result<PathBuf, String> {
    if let Some(bundled) = bundled_beat_model() {
        return Ok(bundled);
    }
    let _guard = MODEL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fs::create_dir_all(model_dir)
        .map_err(|err| format!("failed to create model cache dir: {err}"))?;
    let path = model_dir.join(BEAT_MODEL.name);
    if has_hash(&path, &BEAT_MODEL) {
        return Ok(path);
    }
    let url = format!(
        "https://raw.githubusercontent.com/danigb/beat-this-rs/{MODEL_COMMIT}/models/{}",
        BEAT_MODEL.name
    );
    download_verified(&url, BEAT_MODEL.blake3, &path)?;
    Ok(path)
}

/// Writes the embedded mel front end into `model_dir` unless a copy with the
/// right hash is already there (an older version downloaded the same file).
pub fn ensure_mel_model(model_dir: &Path) -> Result<PathBuf, String> {
    let _guard = MODEL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fs::create_dir_all(model_dir)
        .map_err(|err| format!("failed to create model cache dir: {err}"))?;
    let path = model_dir.join(MEL_MODEL.name);
    if has_hash(&path, &MEL_MODEL) {
        return Ok(path);
    }
    let tmp = path.with_extension(format!("onnx.{}.part", std::process::id()));
    let result = fs::write(&tmp, MEL_BYTES)
        .and_then(|()| fs::rename(&tmp, &path))
        .map_err(|err| format!("failed to write {}: {err}", path.display()));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|()| path)
}

/// Whether the file at `path` matches `model`'s pinned hash.
fn has_hash(path: &Path, model: &ModelFile) -> bool {
    fs::read(path).is_ok_and(|bytes| blake3::hash(&bytes).to_hex().as_str() == model.blake3)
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

type RtenModel = <RtenRuntime as Runtime>::Model;

/// The model type `BeatThis` runs both networks through: the mel front end is
/// always [`BeatModel::Rten`]; the beat network is whichever backend was
/// chosen.
enum BeatModel {
    Rten(Box<RtenModel>),
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    CoreMl(CoreMlBeat),
}

/// The beat network on Core ML, with the `rten` network behind it. A chunk
/// that Core ML fails to run is rerun on `rten`, loading it (and
/// downloading it, if it isn't cached) on the first failure, and every later
/// chunk stays there, so a track is never lost to a Core ML fault.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
struct CoreMlBeat {
    model: &'static overtone_coreml::Model,
    model_dir: PathBuf,
    fallback: Option<Box<RtenModel>>,
    /// Set once any chunk ran on `rten`, so the result isn't labelled Core ML.
    fell_back: Arc<AtomicBool>,
}

impl Model for BeatModel {
    fn run(&mut self, inputs: &[(&str, &Tensor)]) -> anyhow::Result<HashMap<String, Tensor>> {
        match self {
            Self::Rten(model) => model.run(inputs),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Self::CoreMl(beat) => beat.run(inputs),
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl CoreMlBeat {
    fn run(&mut self, inputs: &[(&str, &Tensor)]) -> anyhow::Result<HashMap<String, Tensor>> {
        if self.fallback.is_none() {
            let chunk = inputs
                .first()
                .map(|(_, tensor)| *tensor)
                .ok_or_else(|| anyhow::anyhow!("no input chunk"))?;
            match coreml::run(self.model, chunk) {
                Ok(outputs) => return Ok(outputs),
                Err(error) => {
                    log::warn!("Core ML Beat This! failed, using rten: {error}");
                    self.fell_back.store(true, Ordering::Relaxed);
                    let path = ensure_beat_model(&self.model_dir).map_err(anyhow::Error::msg)?;
                    self.fallback = Some(Box::new(RtenRuntime.load_model(&path)?));
                }
            }
        }
        match self.fallback.as_mut() {
            Some(model) => model.run(inputs),
            None => unreachable!("the fallback was just loaded"),
        }
    }
}

/// `Beat This!` loaded on its best backend, and whether a Core ML run ended
/// up on `rten` anyway (`None` when the backend is `rten` from the start).
struct Loaded {
    beat_this: BeatThis<BeatModel>,
    fell_back: Option<Arc<AtomicBool>>,
}

/// Loads the mel front end on `rten` and the beat network on the best
/// backend: Core ML on Apple silicon, falling back to `rten`, which needs
/// the beat network downloaded. `None` when neither can load, and the caller
/// uses the DSP grid.
fn load_beat_this(model_dir: &Path) -> Option<Loaded> {
    let mel_path = ensure_mel_model(model_dir).ok()?;
    let mel = BeatModel::Rten(Box::new(RtenRuntime.load_model(&mel_path).ok()?));

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if let Some(model) = coreml::model() {
        let fell_back = Arc::new(AtomicBool::new(false));
        let beat = BeatModel::CoreMl(CoreMlBeat {
            model,
            model_dir: model_dir.to_path_buf(),
            fallback: None,
            fell_back: Arc::clone(&fell_back),
        });
        return Some(Loaded {
            beat_this: BeatThis::from_models(mel, beat),
            fell_back: Some(fell_back),
        });
    }

    let beat_path = ensure_beat_model(model_dir).ok()?;
    let beat = BeatModel::Rten(Box::new(RtenRuntime.load_model(&beat_path).ok()?));
    Some(Loaded {
        beat_this: BeatThis::from_models(mel, beat),
        fell_back: None,
    })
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
    let mut loaded = load_beat_this(model_dir);
    let fell_back = loaded.as_ref().and_then(|l| l.fell_back.clone());
    let mut beat_stream = loaded
        .as_mut()
        .and_then(|l| l.beat_this.stream(sample_rate).ok());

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
            let on_coreml = fell_back
                .as_ref()
                .is_some_and(|flag| !flag.load(Ordering::Relaxed));
            let model = if on_coreml { COREML_MODEL } else { RTEN_MODEL };
            (analysis.beats, analysis.downbeats, model.to_string())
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
        grid_review: None,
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

fn band_distance(a: &[f32; SPECTRAL_BANDS], b: &[f32; SPECTRAL_BANDS]) -> f32 {
    let mut sq = 0.0_f32;
    for (x, y) in a.iter().zip(b) {
        let diff = x - y;
        sq += diff * diff;
    }
    sq.sqrt()
}

/// The median of the full bar-to-bar distance matrix. The matrix is
/// symmetric with a zero diagonal, so half of it gives the same answer.
fn median_distance(bars: &[[f32; SPECTRAL_BANDS]]) -> f32 {
    let n = bars.len();
    let mid = n * n / 2;
    if mid < n {
        return 0.0;
    }
    let mut upper = Vec::with_capacity(n * (n - 1) / 2);
    for (i, a) in bars.iter().enumerate() {
        upper.extend(bars[i + 1..].iter().map(|b| band_distance(a, b)));
    }
    // Sorted, the matrix is n zeros and then each of these twice.
    let (_, median, _) = upper.select_nth_unstable_by((mid - n) / 2, f32::total_cmp);
    *median
}

/// Bar-aligned hybrid DSP structural segmentation using an edge-padded Foote
/// checkerboard novelty curve over a bar-synchronous Self-Similarity Matrix
/// built from 8 log-spaced spectral bands, with z-scored height-sorted peak
/// picking and an 8-bar phase prior.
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

    // Aggregate normalized [rms, sub_bass, high_ratio] (for section labeling)
    // and 8 log-spectral bands (for structural novelty) per bar.
    let max_rms = coarse.iter().map(|f| f.rms).fold(1e-5_f32, f32::max);
    let max_sub = coarse.iter().map(|f| f.sub_bass).fold(1e-5_f32, f32::max);
    let last_frame = coarse[coarse.len() - 1];

    let mut bar_features: Vec<[f32; 3]> = Vec::with_capacity(bars.len());
    let mut bar_bands: Vec<[f32; SPECTRAL_BANDS]> = Vec::with_capacity(bars.len());
    for (i, &start) in bars.iter().enumerate() {
        let end = bars.get(i + 1).copied().unwrap_or(duration_sec);
        let mut sum = [0.0_f32; 3];
        let mut band_sum = [0.0_f32; SPECTRAL_BANDS];
        let mut cnt = 0.0_f32;
        for f in coarse {
            if f.time_sec >= start && f.time_sec < end {
                sum[0] += f.rms / max_rms;
                sum[1] += f.sub_bass / max_sub;
                sum[2] += f.high_ratio;
                for (acc, &val) in band_sum.iter_mut().zip(&f.bands) {
                    *acc += val;
                }
                cnt += 1.0;
            }
        }
        if cnt > 0.0 {
            bar_features.push([sum[0] / cnt, sum[1] / cnt, sum[2] / cnt]);
            let mut mean_bands = [0.0_f32; SPECTRAL_BANDS];
            for (dst, &acc) in mean_bands.iter_mut().zip(&band_sum) {
                *dst = acc / cnt;
            }
            bar_bands.push(mean_bands);
        } else {
            bar_features.push([0.0, 0.0, 0.0]);
            bar_bands.push(last_frame.bands);
        }
    }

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

    // Z-score each spectral band across the track so every band contributes
    // equally to the bar-to-bar Euclidean distance.
    for dim in 0..SPECTRAL_BANDS {
        let mean = bar_bands.iter().map(|b| b[dim]).sum::<f32>() / (n as f32);
        let var = bar_bands
            .iter()
            .map(|b| {
                let d = b[dim] - mean;
                d * d
            })
            .sum::<f32>()
            / (n as f32);
        let denom = var.sqrt() + 1e-6;
        for b in &mut bar_bands {
            b[dim] = (b[dim] - mean) / denom;
        }
    }

    // Bar-to-bar similarity: exp(-d / median(d)) of the Euclidean distances.
    // The novelty curve reads it only near the diagonal, so it's computed
    // there on demand instead of as a matrix, which a long mix makes huge.
    let inv_scale = 1.0 / (median_distance(&bar_bands) + 1e-9);
    let similarity =
        |r: usize, c: usize| (-band_distance(&bar_bands[r], &bar_bands[c]) * inv_scale).exp();

    // Edge-padded Foote checkerboard novelty along the bar sequence (half-width = 4 bars).
    let half = 4_usize;
    let mut novelty = vec![0.0_f32; n];
    let inv_area = 1.0 / ((half * half) as f32);
    let clamp_idx = |i: usize, offset: usize| (i + offset).saturating_sub(half).min(n - 1);
    for (i, nov) in novelty.iter_mut().enumerate() {
        let mut same = 0.0_f32;
        let mut cross = 0.0_f32;
        for a in 0..half {
            let r0 = clamp_idx(i, a);
            let r1 = clamp_idx(i, half + a);
            for b in 0..half {
                let c0 = clamp_idx(i, b);
                let c1 = clamp_idx(i, half + b);
                same += similarity(r0, c0) + similarity(r1, c1);
                cross += similarity(r0, c1);
            }
        }
        *nov = (same - 2.0 * cross) * inv_area;
    }

    // Z-score novelty, add an 8-bar best-phase prior, then pick local peaks
    // in descending height order spaced at least 8 bars apart.
    let mean_nov = novelty.iter().sum::<f32>() / (n as f32);
    let std_nov = (novelty
        .iter()
        .map(|&v| {
            let d = v - mean_nov;
            d * d
        })
        .sum::<f32>()
        / (n as f32))
        .sqrt();
    let mut z: Vec<f32> = novelty
        .iter()
        .map(|&v| (v - mean_nov) / (std_nov + 1e-9))
        .collect();

    let grid_bars = 8_usize;
    let grid_bonus = 0.5_f32;
    let peak_threshold_sigma = 0.3_f32;
    let min_gap = 8_usize;

    let best_phase = (0..grid_bars)
        .max_by(|&p1, &p2| {
            let s1: f32 = z.iter().skip(p1).step_by(grid_bars).sum();
            let s2: f32 = z.iter().skip(p2).step_by(grid_bars).sum();
            s1.total_cmp(&s2)
        })
        .unwrap_or(0);
    for (i, val) in z.iter_mut().enumerate() {
        if i % grid_bars == best_phase {
            *val += grid_bonus;
        }
    }

    let mut candidates: Vec<usize> = (1..n.saturating_sub(1))
        .filter(|&i| z[i] >= z[i - 1] && z[i] > z[i + 1] && z[i] > peak_threshold_sigma)
        .collect();
    candidates.sort_by(|&a, &b| z[b].total_cmp(&z[a]).then_with(|| a.cmp(&b)));

    let mut kept: Vec<usize> = Vec::new();
    for i in candidates {
        if kept.iter().all(|&j| i.abs_diff(j) >= min_gap) {
            kept.push(i);
        }
    }
    kept.sort_unstable();

    let mut boundary_bars = Vec::with_capacity(kept.len() + 1);
    boundary_bars.push(0);
    for idx in kept {
        if idx != 0 {
            boundary_bars.push(idx);
        }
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
    band_bins: [(usize, usize); SPECTRAL_BANDS],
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
        let band_bins = log_band_bins(sr, FEATURE_FFT_SIZE, fft_out.len());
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
            band_bins,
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
        let mut band_energy = [0.0_f32; SPECTRAL_BANDS];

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
            for (energy, &(lo, hi)) in band_energy.iter_mut().zip(&self.band_bins) {
                let mut sum = 0.0_f32;
                for c in &self.fft_out[lo..hi] {
                    sum += c.re * c.re + c.im * c.im;
                }
                *energy = sum;
            }
        }

        let sub_bass = sub_energy.sqrt();
        let high_ratio = if total_energy > 1e-9 {
            (high_energy / total_energy).sqrt().clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut bands = [0.0_f32; SPECTRAL_BANDS];
        for (dst, &energy) in bands.iter_mut().zip(&band_energy) {
            *dst = (energy + 1e-10).log10();
        }

        self.frames.push(CoarseFrame {
            time_sec: (self.frame_index as f32) * FEATURE_HOP_SEC,
            rms,
            sub_bass,
            high_ratio,
            bands,
        });
        self.frame_index += 1;
    }
}

/// Computes `SPECTRAL_BANDS` log-spaced FFT bin ranges `[lo, hi)` spanning
/// 30 Hz to `min(16 kHz, 0.49 * sample_rate)`, guaranteeing at least one bin
/// per band.
fn log_band_bins(
    sample_rate: u32,
    fft_size: usize,
    num_bins: usize,
) -> [(usize, usize); SPECTRAL_BANDS] {
    let bin_hz = (sample_rate as f32) / (fft_size as f32);
    let f_min = 30.0_f32;
    let f_max = 16_000.0_f32
        .min((sample_rate as f32) * 0.49)
        .max(f_min + 1.0);
    let ratio = (f_max / f_min).powf(1.0 / (SPECTRAL_BANDS as f32));
    let mut out = [(0_usize, 1_usize); SPECTRAL_BANDS];
    for (i, slot) in out.iter_mut().enumerate() {
        let lo_hz = f_min * ratio.powf(i as f32);
        let hi_hz = f_min * ratio.powf((i + 1) as f32);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let lo = (lo_hz / bin_hz).ceil().max(0.0) as usize;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let hi = (hi_hz / bin_hz).ceil().max(0.0) as usize;
        if lo < hi && hi <= num_bins {
            *slot = (lo, hi);
        } else {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let center = (f32::midpoint(lo_hz, hi_hz) / bin_hz)
                .round()
                .clamp(0.0, (num_bins.saturating_sub(1)) as f32) as usize;
            *slot = (center, (center + 1).min(num_bins));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use sha2::{Digest, Sha256};

    #[test]
    fn half_the_distances_give_the_full_matrix_median() {
        let mut seed = 7_u32;
        for n in 1..=40 {
            let bars: Vec<[f32; SPECTRAL_BANDS]> = (0..n)
                .map(|_| {
                    std::array::from_fn(|_| {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        // Few distinct values, so distances repeat.
                        f32::from((seed >> 29) as u8)
                    })
                })
                .collect();
            let mut full: Vec<f32> = bars
                .iter()
                .flat_map(|a| bars.iter().map(|b| band_distance(a, b)))
                .collect();
            full.sort_by(f32::total_cmp);
            let expected = full[full.len() / 2];
            assert_eq!(
                median_distance(&bars).to_bits(),
                expected.to_bits(),
                "{n} bars"
            );
        }
    }

    /// A four-on-the-floor drum loop at `bpm`: a kick on every beat and a
    /// clap on beats two and four, mono at 44.1 kHz.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn drum_loop(bpm: f32, seconds: f32) -> Vec<f32> {
        const RATE: f32 = 44_100.0;
        let beat = 60.0 / bpm;
        let mut samples = vec![0.0_f32; (seconds * RATE) as usize];
        let mut noise = 0x2545_F491_4F6C_DD1D_u64;
        let mut beat_index = 0_u32;
        loop {
            let start = (beat_index as f32 * beat * RATE) as usize;
            if start >= samples.len() {
                break;
            }
            for i in 0..(0.3 * RATE) as usize {
                let Some(sample) = samples.get_mut(start + i) else {
                    break;
                };
                let t = i as f32 / RATE;
                // Kick: a sine sweeping down from 130 to 50 Hz.
                let phase =
                    std::f32::consts::TAU * (50.0 * t + 80.0 * (1.0 - (-30.0 * t).exp()) / 30.0);
                *sample += 0.8 * phase.sin() * (-12.0 * t).exp();
            }
            let hat = start;
            let clap = beat_index % 2 == 1;
            for i in 0..if clap { (0.12 * RATE) as usize } else { 0 } {
                let Some(sample) = samples.get_mut(hat + i) else {
                    break;
                };
                noise ^= noise << 13;
                noise ^= noise >> 7;
                noise ^= noise << 17;
                let white = (noise >> 40) as f32 / (1_u64 << 24) as f32 * 2.0 - 1.0;
                *sample += 0.4 * white * (-40.0 * i as f32 / RATE).exp();
            }
            beat_index += 1;
        }
        samples
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn listed_sha256(path: &str) -> String {
        let sums = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/models/SHA256SUMS"));
        sums.lines()
            .find_map(|line| line.strip_suffix(path).map(str::trim_end))
            .unwrap_or_else(|| panic!("{path} isn't in SHA256SUMS"))
            .to_owned()
    }

    #[test]
    fn embedded_mel_model_matches_its_hashes() {
        assert_eq!(
            blake3::hash(MEL_BYTES).to_hex().as_str(),
            MEL_MODEL.blake3,
            "the embedded mel model isn't the pinned one"
        );
        assert_eq!(
            sha256_hex(MEL_BYTES),
            listed_sha256("mel_spectrogram.onnx"),
            "models/SHA256SUMS is out of date"
        );
    }

    /// `scripts/fetch-beat-model.sh` stages the bundled copy. A different
    /// commit would fail the hash check and quietly download the model again.
    #[test]
    fn the_app_bundles_the_pinned_beat_model() {
        let script = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/fetch-beat-model.sh"
        ));
        assert!(script.contains(&format!("commit={MODEL_COMMIT}\n")));
        assert!(script.contains(BEAT_MODEL.name));
        let (exe, model) = if cfg!(target_os = "macos") {
            (
                "/Applications/Overtone.app/Contents/MacOS/Overtone",
                "/Applications/Overtone.app/Contents/Resources/models/beat_this_small.onnx",
            )
        } else {
            (
                "/usr/bin/Overtone",
                "/usr/lib/Overtone/models/beat_this_small.onnx",
            )
        };
        assert_eq!(
            beat_models_beside(Path::new(exe)).first(),
            Some(&PathBuf::from(model))
        );
        // `just dev-optimized` runs the binary from target/release, where
        // tauri-build copied the resources.
        assert!(
            beat_models_beside(Path::new("/repo/target/release/Overtone")).contains(
                &PathBuf::from("/repo/target/release/models/beat_this_small.onnx")
            )
        );
    }

    #[test]
    fn ensure_mel_model_writes_and_repairs_the_embedded_copy() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = ensure_mel_model(dir.path()).expect("write");
        assert_eq!(fs::read(&path).expect("read"), MEL_BYTES);
        // A truncated copy (an interrupted older download) is replaced.
        fs::write(&path, &MEL_BYTES[..100]).expect("truncate");
        assert_eq!(ensure_mel_model(dir.path()).expect("repair"), path);
        assert_eq!(fs::read(&path).expect("read"), MEL_BYTES);
        // Nothing else is left behind.
        assert_eq!(fs::read_dir(dir.path()).expect("list").count(), 1);
    }

    /// The `rten` beat network, downloaded once into a shared temporary
    /// folder. `None` when it can't be fetched (offline), and the comparing
    /// tests skip.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn rten_models() -> Option<(PathBuf, PathBuf)> {
        let dir = std::env::temp_dir().join("overtone-beat-this-test-models");
        let mel = ensure_mel_model(&dir).ok()?;
        let beat = ensure_beat_model(&dir).ok()?;
        Some((mel, beat))
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn f_measure(reference: &[f32], test: &[f32]) -> f64 {
        if reference.is_empty() && test.is_empty() {
            return 1.0;
        }
        let mut used = vec![false; test.len()];
        let mut hits = 0_usize;
        for &r in reference {
            let best = test
                .iter()
                .enumerate()
                .filter(|(i, _)| !used[*i])
                .map(|(i, &t)| (i, (t - r).abs()))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((i, d)) = best
                && d <= 0.07
            {
                used[i] = true;
                hits += 1;
            }
        }
        let precision = hits as f64 / test.len().max(1) as f64;
        let recall = hits as f64 / reference.len().max(1) as f64;
        if precision + recall > 0.0 {
            2.0 * precision * recall / (precision + recall)
        } else {
            0.0
        }
    }

    /// Core ML takes one fixed 1500-frame chunk. Short chunks are padded and
    /// their outputs cut back, and a chunk that can't fit is refused.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn coreml_pads_short_chunks_and_refuses_long_ones() {
        let model = coreml::model().expect("Core ML loads the embedded model");
        for frames in [1, 12, 500, 1499, coreml::CHUNK_FRAMES] {
            let chunk = Tensor {
                shape: vec![1, frames, coreml::MELS],
                data: vec![0.1; frames * coreml::MELS],
            };
            let outputs = coreml::run(model, &chunk).expect("runs");
            for name in ["beat_logits", "downbeat_logits"] {
                let output = &outputs[name];
                assert_eq!(output.data.len(), frames, "{name} at {frames} frames");
                assert!(output.data.iter().all(|v| v.is_finite()));
            }
        }
        let too_long = Tensor {
            shape: vec![1, 1501, coreml::MELS],
            data: vec![0.0; 1501 * coreml::MELS],
        };
        assert!(coreml::run(model, &too_long).is_err());
    }

    /// The embedded Core ML files are the ones the converter produced.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn embedded_coreml_model_matches_its_checksums() {
        let sums = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/models/SHA256SUMS"));
        for (name, bytes) in &coreml::FILES {
            let path = format!("beat-this-small.mlmodelc/{name}");
            assert_eq!(
                listed_sha256(&path),
                sha256_hex(bytes),
                "{path}: rerun scripts/convert-beat-this-coreml.py"
            );
        }
        assert_eq!(
            sums.lines()
                .filter(|line| line.contains("  beat-this-small.mlmodelc/"))
                .count(),
            coreml::FILES.len(),
            "SHA256SUMS lists other Beat This! files"
        );
    }

    /// Core ML and `rten` run the same network, so on a clear drum loop,
    /// longer than two chunks, their beats and downbeats agree. On real
    /// tracks the spike measured a mean beat F of 0.92 against `rten`
    /// (`engineering/decisions/apple-on-device-ai.md`); a clean loop should
    /// do better, so this asks for 0.95 on beats and 0.6 on downbeats.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn coreml_matches_rten() {
        let Some((mel, beat)) = rten_models() else {
            eprintln!("skipped: the rten Beat This! model isn't downloadable here");
            return;
        };
        let mut rten = BeatThis::new(&RtenRuntime, &mel, &beat).expect("rten");
        let coreml_beat = BeatModel::CoreMl(CoreMlBeat {
            model: coreml::model().expect("Core ML"),
            model_dir: PathBuf::new(),
            fallback: None,
            fell_back: Arc::new(AtomicBool::new(false)),
        });
        let mel_model = BeatModel::Rten(Box::new(RtenRuntime.load_model(&mel).expect("mel")));
        let mut hybrid = BeatThis::from_models(mel_model, coreml_beat);

        // 5 s is one chunk padded to 1500 frames, 75 s spans three chunks.
        for (seconds, bpm) in [(5.0, 128.0), (75.0, 128.0), (75.0, 174.0)] {
            let samples = drum_loop(bpm, seconds);
            let a = rten.analyze_audio(&samples, 44_100).expect("rten");
            let b = hybrid.analyze_audio(&samples, 44_100).expect("Core ML");
            eprintln!(
                "{seconds} s at {bpm}: rten {} beats, Core ML {} beats",
                a.beats.len(),
                b.beats.len()
            );
            let beats = f_measure(&a.beats, &b.beats);
            let downbeats = f_measure(&a.downbeats, &b.downbeats);
            if seconds > 30.0 {
                assert!(beats >= 0.95, "{seconds} s at {bpm}: beat F {beats}");
                // Identical bars carry little downbeat cue, so this is looser than the
                // 0.81 the spike measured on real tracks.
                assert!(
                    downbeats >= 0.6,
                    "{seconds} s at {bpm}: downbeat F {downbeats}"
                );
                let (x, y) = (estimate_bpm(&a.beats), estimate_bpm(&b.beats));
                assert!((x - y).abs() <= 0.5, "tempo {x} against {y}");
                assert!((y - bpm).abs() <= 1.0, "Core ML tempo {y} for a {bpm} loop");
            }
            // A 5 s clip is too short to settle on a phase, so there only the
            // run itself and the output lengths are checked.
            assert_eq!(a.beat_logits.len(), b.beat_logits.len());
        }
    }

    /// A chunk Core ML can't run goes to `rten`, and the result says so.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn coreml_failure_falls_back_to_rten() {
        let dir = std::env::temp_dir().join("overtone-beat-this-test-models");
        if ensure_beat_model(&dir).is_err() {
            eprintln!("skipped: the rten Beat This! model isn't downloadable here");
            return;
        }
        let fell_back = Arc::new(AtomicBool::new(false));
        let mut beat = CoreMlBeat {
            model: coreml::model().expect("Core ML"),
            model_dir: dir,
            fallback: None,
            fell_back: Arc::clone(&fell_back),
        };
        // Core ML refuses 1501 frames; rten's network takes any length.
        let chunk = Tensor {
            shape: vec![1, 1501, coreml::MELS],
            data: vec![0.0; 1501 * coreml::MELS],
        };
        let outputs = beat.run(&[("spectrogram", &chunk)]).expect("rten runs it");
        assert!(fell_back.load(Ordering::Relaxed));
        assert!(!outputs.is_empty());
    }

    /// Through the real entry point on a WAV file: Core ML needs no download,
    /// so this runs offline, labels the result, and handles a track shorter
    /// than one chunk.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn analyze_beat_structure_uses_coreml_on_apple_silicon() {
        use overtone_testkit::{Fixture, Signal, write_samples};

        let dir = tempfile::TempDir::new().expect("tempdir");
        for (name, seconds) in [("short.wav", 3.0), ("long.wav", 45.0)] {
            let signal = Signal {
                channels: 1,
                seconds,
                ..Signal::cd(20_000.0)
            };
            let path = dir.path().join(name);
            write_samples(
                &path,
                &drum_loop(124.0, seconds),
                &signal,
                Fixture::Wav { bits: 16 },
            )
            .expect("write");
            let structure =
                analyze_beat_structure(&path, &dir.path().join("models")).expect("analyzes");
            assert_eq!(structure.model_used, COREML_MODEL, "{name}");
            assert!(is_model_result(&structure));
            if seconds > 30.0 {
                assert!(
                    (structure.bpm - 124.0).abs() <= 1.0,
                    "{name}: {} BPM",
                    structure.bpm
                );
            }
        }
    }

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
            grid_review: None,
        };
        assert!(!is_model_result(&structure));
        structure.model_used = RTEN_MODEL.to_owned();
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
            let (rms, sub, high, bands) = match bar {
                16..=31 => (0.95, 0.9, 0.5, [2.0, 2.0, 1.5, 1.0, 1.0, 1.0, 0.5, 0.5]),
                32..=47 => (0.4, 0.08, 0.6, [-1.0, -0.5, 0.5, 1.5, 1.8, 1.5, 1.0, 0.5]),
                _ => (
                    0.2,
                    0.1,
                    0.2,
                    [-1.5, -1.5, -1.0, -0.5, -0.5, -1.0, -1.5, -2.0],
                ),
            };
            coarse.push(CoarseFrame {
                time_sec: t,
                rms,
                sub_bass: sub,
                high_ratio: high,
                bands,
            });
        }
        let downbeats: Vec<f32> = (0..64).map(|b| (b as f32) * 2.0).collect();
        let beats: Vec<f32> = (0..256).map(|b| (b as f32) * 0.5).collect();
        let (phrases, sections) = segment_structure(&coarse, &beats, &downbeats, 128.0);
        assert!(phrases.len() >= 3, "expected >=3 phrases, got {phrases:?}");
        assert!(
            sections.iter().any(|s| s.kind == SectionKind::Drop),
            "expected a Drop section in {sections:?}"
        );
    }

    #[test]
    fn segments_timbre_shift_at_constant_energy() {
        // 48-bar track with identical RMS/sub/high throughout, but a clear
        // spectral shift at bars 16 and 32.
        let mut coarse = Vec::new();
        for i in 0_usize..(96 * 4) {
            let t = (i as f32) * FEATURE_HOP_SEC;
            let bar = i / 8;
            let bands = match bar {
                16..=31 => [-1.0, -1.0, 0.0, 2.0, 2.0, 1.5, 0.0, -1.0],
                _ => [2.0, 1.5, 0.0, -1.0, -1.0, -1.0, 1.5, 2.0],
            };
            coarse.push(CoarseFrame {
                time_sec: t,
                rms: 0.6,
                sub_bass: 0.5,
                high_ratio: 0.4,
                bands,
            });
        }
        let downbeats: Vec<f32> = (0..48).map(|b| (b as f32) * 2.0).collect();
        let beats: Vec<f32> = (0..192).map(|b| (b as f32) * 0.5).collect();
        let (phrases, _) = segment_structure(&coarse, &beats, &downbeats, 96.0);
        assert!(
            phrases.iter().any(|&p| (p - 32.0).abs() <= 2.0),
            "expected boundary near 32s (bar 16), got {phrases:?}"
        );
        assert!(
            phrases.iter().any(|&p| (p - 64.0).abs() <= 2.0),
            "expected boundary near 64s (bar 32), got {phrases:?}"
        );
    }
}
