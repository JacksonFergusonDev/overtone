//! Cross-platform 10 Hz instrument activity (drums, bass, vocals, other) and
//! short-term loudness via pure-Rust `rten`.
//!
//! Used on Linux, Windows, and Macs without Apple's Music Understanding.
//!
//! - **Drums, bass, other:** chunked Open-Unmix `umxhq` (MIT weights, 20 s
//!   fixed-shape FP32 ONNX chunks with 1 s overlap on each side), reduced
//!   directly from output STFT magnitudes to frame power via Parseval's
//!   theorem without running ISTFT. One stem model is loaded at a time to keep
//!   peak memory around 200 MB.
//! - **Vocals:** 50/50 log-space fusion of `umxhq` vocal relative dB and
//!   YAMNet ONNX (Apache-2.0, 16.1 MB) vocal/singing log-probability, which
//!   suppresses `umxhq`'s synth bleed on instrumental electronic tracks (see
//!   `engineering/spikes/music-analysis-alternatives/results.md`).
//! - **Loudness:** `ebur128` integrated and 3 s short-term loudness sampled at
//!   the same 0.1 s step.

use std::f32::consts::PI;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use beat_this::{Model, RtenRuntime, Runtime, Tensor};
use overtone_model::TimeRange;
use realfft::RealFftPlanner;

use super::decode::Decoder;
use super::source::Source;
use crate::AudioError;
use crate::resample::{StereoResampler, downmix_to_stereo};

/// Model identifier recorded alongside cross-platform activity results.
pub const ACTIVITY_MODEL: &str = "umxhq_yamnet_rten";
/// Seconds between activity and loudness curve samples (10 Hz), matching
/// `overtone_core::music_map::CURVE_INTERVAL_SEC`.
pub const CURVE_INTERVAL_SEC: f32 = 0.1;

/// Open-Unmix `umxhq` STFT and chunk constants (44.1 kHz, 20 s fixed chunk,
/// 1 s overlap on each side).
const UMX_SR: u32 = 44_100;
const N_FFT: usize = 4096;
const HOP: usize = 1024;
const BINS: usize = N_FFT / 2 + 1; // 2049
const CHUNK_FRAMES: usize = 860; // ~20.0 s at 44.1 kHz
const OVERLAP_FRAMES: usize = 43; // ~1.0 s each side

/// YAMNet constants (16 kHz mono, 0.48 s patch hop, 30 s inference chunks).
const YAMNET_SR: u32 = 16_000;
const YAMNET_CHUNK_SAMPLES: usize = (YAMNET_SR as usize) * 30;
const YAMNET_PATCH_HOP_SEC: f64 = 0.48;
/// AudioSet indices in `yamnet_class_map.csv` representing vocal/singing
/// activity: Speech (0), Singing (24), Choir (25), Chant (27), Rapping (31),
/// Vocal music (249), A capella (250).
const YAMNET_VOCAL_INDICES: [usize; 7] = [0, 24, 25, 27, 31, 249, 250];
const YAMNET_NUM_CLASSES: usize = 521;

/// Calibrated relative-dB midpoints (mapped to activity 0.5) from the 50-track
/// benchmark in `engineering/spikes/music-analysis-alternatives/results.md`.
const DRUM_MID_DB: f32 = -35.0;
const BASS_MID_DB: f32 = -19.0;
const OTHER_MID_DB: f32 = -37.0;
const VOCAL_FUSED_MID_DB: f32 = -22.0;

/// Hysteresis thresholds and smoothing for activity `TimeRange` spans.
const SPAN_ON_LEVEL: f32 = 0.50;
const SPAN_OFF_LEVEL: f32 = 0.35;
const SPAN_MIN_GAP_SEC: f32 = 0.50;
const SPAN_MIN_DUR_SEC: f32 = 0.40;

const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const DEFAULT_UMX_BASE_URL: &str =
    "https://github.com/JacksonFergusonDev/overtone/releases/download/models-umxhq-v1";
const YAMNET_URL: &str = "https://huggingface.co/andrelgomes/yamnet-onnx/resolve/8a03a1572569685c42fdbef54ff36435dbaaf689/yamnet.onnx";

struct ModelSpec {
    name: &'static str,
    blake3: &'static str,
    bytes: usize,
}

const UMX_MODELS: [ModelSpec; 4] = [
    ModelSpec {
        bytes: 35_637_594,
        name: "umxhq_vocals.onnx",
        blake3: "c50faa191e692e8b8cfd4fc33d66e6f43ff3775ec9b1e453b0dc90f5c877b6bf",
    },
    ModelSpec {
        bytes: 35_637_594,
        name: "umxhq_drums.onnx",
        blake3: "8b1827cece4dec5838b034dd35b535113daff74834d671aa6e31f12a670404a3",
    },
    ModelSpec {
        bytes: 35_637_594,
        name: "umxhq_bass.onnx",
        blake3: "4ec17850b69ce293fd11cbb55a04f1e28091ed197e949ce3f35586550d539e78",
    },
    ModelSpec {
        bytes: 35_637_594,
        name: "umxhq_other.onnx",
        blake3: "136e971cc067abf113d21b61927929991193a75459e03a3614d5d5af0dcac2e9",
    },
];

const YAMNET_MODEL: ModelSpec = ModelSpec {
    name: "yamnet.onnx",
    bytes: 16_093_603,
    blake3: "4be85fafeb70c4c97e9f8075f463864ea26905f95e6aa2a924a64167a17b2c55",
};

static MODEL_LOCK: Mutex<()> = Mutex::new(());

/// Verified paths to the five ONNX models used by [`analyze_activity`].
#[derive(Debug, Clone)]
pub struct ActivityModelPaths {
    pub vocals: PathBuf,
    pub drums: PathBuf,
    pub bass: PathBuf,
    pub other: PathBuf,
    pub yamnet: PathBuf,
}

/// 10 Hz instrument activity curves, active spans, and loudness measurements
/// for one track.
#[derive(Debug, Clone)]
pub struct ActivityResult {
    pub duration_sec: f32,
    pub curve_interval_sec: f32,
    pub drums: Vec<f32>,
    pub drum_spans: Vec<TimeRange>,
    pub bass: Vec<f32>,
    pub bass_spans: Vec<TimeRange>,
    pub vocals: Vec<f32>,
    pub vocal_spans: Vec<TimeRange>,
    pub other: Vec<f32>,
    pub other_spans: Vec<TimeRange>,
    pub short_term_lufs: Vec<f32>,
    pub integrated_lufs: Option<f32>,
}

/// Ensures the four `umxhq` 20 s-chunk ONNX models and `yamnet.onnx` exist in
/// `model_dir` (or `OVERTONE_ACTIVITY_MODELS_DIR` if set), downloading any
/// missing or corrupted file and verifying its BLAKE3 hash.
pub fn ensure_activity_models(model_dir: &Path) -> Result<ActivityModelPaths, String> {
    ensure_activity_models_with_progress(model_dir, &|_, _| {})
}

/// Reports the bytes downloaded and the total for the missing models.
pub fn ensure_activity_models_with_progress(
    model_dir: &Path,
    on_download: &dyn Fn(usize, usize),
) -> Result<ActivityModelPaths, String> {
    let _guard = MODEL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = std::env::var_os("OVERTONE_ACTIVITY_MODELS_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| model_dir.to_path_buf(), PathBuf::from);
    fs::create_dir_all(&root).map_err(|err| {
        format!(
            "failed to create activity model dir {}: {err}",
            root.display()
        )
    })?;

    let umx_base = std::env::var("OVERTONE_UMX_MODELS_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_UMX_BASE_URL.to_owned());
    let umx_base = umx_base.trim_end_matches('/');

    let stems = UMX_MODELS.map(|spec| root.join(spec.name));
    let yamnet = root.join(YAMNET_MODEL.name);
    let missing: Vec<_> = UMX_MODELS
        .iter()
        .zip(&stems)
        .map(|(spec, path)| (spec, path, format!("{umx_base}/{}", spec.name)))
        .chain([(&YAMNET_MODEL, &yamnet, YAMNET_URL.to_owned())])
        .filter(|(spec, path, _)| !has_hash(path, spec.blake3))
        .collect();
    let total = missing.iter().map(|(spec, _, _)| spec.bytes).sum();
    let mut downloaded = 0;
    if total > 0 {
        on_download(0, total);
    }
    for (spec, path, url) in missing {
        download_verified(&url, spec.blake3, path, &|bytes| {
            on_download(downloaded + bytes, total);
        })?;
        downloaded += spec.bytes;
        on_download(downloaded, total);
    }

    let [vocals, drums, bass, other] = stems;
    Ok(ActivityModelPaths {
        vocals,
        drums,
        bass,
        other,
        yamnet,
    })
}

/// Whether all five verified activity models are already cached on disk.
pub fn models_cached(model_dir: &Path) -> bool {
    let root = std::env::var_os("OVERTONE_ACTIVITY_MODELS_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| model_dir.to_path_buf(), PathBuf::from);
    UMX_MODELS
        .iter()
        .all(|spec| has_hash(&root.join(spec.name), spec.blake3))
        && has_hash(&root.join(YAMNET_MODEL.name), YAMNET_MODEL.blake3)
}

fn has_hash(path: &Path, expected_hex: &str) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
            }
            Err(_) => return false,
        }
    }
    hasher.finalize().to_hex().as_str() == expected_hex
}

fn download_verified(
    url: &str,
    blake3_hex: &str,
    dest: &Path,
    on_bytes: &dyn Fn(usize),
) -> Result<(), String> {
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
        let mut bytes = 0;
        let mut last_update = Instant::now();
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
            bytes += n;
            if last_update.elapsed() >= Duration::from_millis(250) {
                on_bytes(bytes);
                last_update = Instant::now();
            }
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

/// Runs chunked `umxhq` + `yamnet.onnx` instrument activity and `ebur128`
/// loudness analysis on `path`.
pub fn analyze_activity(path: &Path, model_dir: &Path) -> Result<ActivityResult, AudioError> {
    let models = ensure_activity_models(model_dir).map_err(|message| AudioError::Decode {
        path: path.to_path_buf(),
        message,
    })?;
    analyze_activity_with_models(path, &models)
}

/// Like [`analyze_activity`], using already-resolved [`ActivityModelPaths`].
pub fn analyze_activity_with_models(
    path: &Path,
    models: &ActivityModelPaths,
) -> Result<ActivityResult, AudioError> {
    analyze_activity_with_progress(path, models, &|_, _| {})
}

/// Reports the completed and total Open-Unmix inference chunks.
pub fn analyze_activity_with_progress(
    path: &Path,
    models: &ActivityModelPaths,
    on_chunk: &dyn Fn(usize, usize),
) -> Result<ActivityResult, AudioError> {
    let DecodedActivityAudio {
        left,
        right,
        mono16,
    } = decode_for_activity(path)?;
    if left.is_empty() {
        return Err(AudioError::Decode {
            path: path.to_path_buf(),
            message: "no audio frames decoded".into(),
        });
    }

    let dur_sec = (left.len() as f64) / f64::from(UMX_SR);
    #[allow(clippy::cast_possible_truncation)]
    let duration_sec = dur_sec as f32;
    let (short_term_lufs, integrated_lufs) = measure_loudness(&left, &right);

    let (mix_db, stem_dbs) = run_umxhq_stems(&left, &right, dur_sec, models, path, on_chunk)?;
    let yamnet_db = run_yamnet_vocals(&mono16, dur_sec, &models.yamnet, path)?;

    let n_out = stem_dbs[0].len();
    let vocals_fused_db: Vec<f32> = (0..n_out)
        .map(|i| {
            let u = stem_dbs[0][i] - mix_db;
            let y = yamnet_db.get(i).copied().unwrap_or(-60.0);
            f32::midpoint(u, y)
        })
        .collect();
    let drums_db: Vec<f32> = stem_dbs[1].iter().map(|&v| v - mix_db).collect();
    let bass_db: Vec<f32> = stem_dbs[2].iter().map(|&v| v - mix_db).collect();
    let other_db: Vec<f32> = stem_dbs[3].iter().map(|&v| v - mix_db).collect();

    let vocals: Vec<f32> = vocals_fused_db
        .iter()
        .map(|&d| db_to_activity(d, VOCAL_FUSED_MID_DB))
        .collect();
    let drums: Vec<f32> = drums_db
        .iter()
        .map(|&d| db_to_activity(d, DRUM_MID_DB))
        .collect();
    let bass: Vec<f32> = bass_db
        .iter()
        .map(|&d| db_to_activity(d, BASS_MID_DB))
        .collect();
    let other: Vec<f32> = other_db
        .iter()
        .map(|&d| db_to_activity(d, OTHER_MID_DB))
        .collect();

    let vocal_spans = extract_spans(
        &vocals,
        CURVE_INTERVAL_SEC,
        SPAN_ON_LEVEL,
        SPAN_OFF_LEVEL,
        SPAN_MIN_GAP_SEC,
        SPAN_MIN_DUR_SEC,
    );
    let drum_spans = extract_spans(
        &drums,
        CURVE_INTERVAL_SEC,
        SPAN_ON_LEVEL,
        SPAN_OFF_LEVEL,
        SPAN_MIN_GAP_SEC,
        SPAN_MIN_DUR_SEC,
    );
    let bass_spans = extract_spans(
        &bass,
        CURVE_INTERVAL_SEC,
        SPAN_ON_LEVEL,
        SPAN_OFF_LEVEL,
        SPAN_MIN_GAP_SEC,
        SPAN_MIN_DUR_SEC,
    );
    let other_spans = extract_spans(
        &other,
        CURVE_INTERVAL_SEC,
        SPAN_ON_LEVEL,
        SPAN_OFF_LEVEL,
        SPAN_MIN_GAP_SEC,
        SPAN_MIN_DUR_SEC,
    );

    Ok(ActivityResult {
        duration_sec,
        curve_interval_sec: CURVE_INTERVAL_SEC,
        drums,
        drum_spans,
        bass,
        bass_spans,
        vocals,
        vocal_spans,
        other,
        other_spans,
        short_term_lufs,
        integrated_lufs,
    })
}

/// Decodes `path` once into 44.1 kHz stereo `(left, right)` for `umxhq` and
/// `ebur128`, plus 16 kHz mono for `yamnet.onnx`.
struct DecodedActivityAudio {
    left: Vec<f32>,
    right: Vec<f32>,
    mono16: Vec<f32>,
}

impl DecodedActivityAudio {
    /// Moves interleaved stereo at both rates into the outputs, leaving the
    /// buffers empty.
    fn take(&mut self, stereo_44k: &mut Vec<f32>, stereo_16k: &mut Vec<f32>) {
        for &[l, r] in stereo_44k.as_chunks::<2>().0 {
            self.left.push(l);
            self.right.push(r);
        }
        for &[l, r] in stereo_16k.as_chunks::<2>().0 {
            self.mono16.push(f32::midpoint(l, r));
        }
        stereo_44k.clear();
        stereo_16k.clear();
    }
}

fn decode_for_activity(path: &Path) -> Result<DecodedActivityAudio, AudioError> {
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

    split_for_activity(&mut source)
}

/// Resamples block by block into the three outputs, so a long recording is
/// never held in a second, interleaved copy.
fn split_for_activity(source: &mut Source) -> Result<DecodedActivityAudio, AudioError> {
    let src_rate = source.info().sample_rate_hz.max(1);
    let mut to_44k = StereoResampler::new(src_rate, UMX_SR);
    let mut to_16k = StereoResampler::new(src_rate, YAMNET_SR);
    let mut stereo_raw = Vec::with_capacity(8192);
    let mut stereo_44k = Vec::new();
    let mut stereo_16k = Vec::new();
    let mut audio = DecodedActivityAudio {
        left: Vec::new(),
        right: Vec::new(),
        mono16: Vec::new(),
    };

    while let Some(block) = source.next_block()? {
        if block.sample_rate > 0 {
            to_44k.set_source_rate(block.sample_rate, &mut stereo_44k);
            to_16k.set_source_rate(block.sample_rate, &mut stereo_16k);
        }
        stereo_raw.clear();
        downmix_to_stereo(block.samples, block.channels, &mut stereo_raw);
        to_44k.push(&stereo_raw, &mut stereo_44k);
        to_16k.push(&stereo_raw, &mut stereo_16k);
        audio.take(&mut stereo_44k, &mut stereo_16k);
    }
    to_44k.finish(&mut stereo_44k);
    to_16k.finish(&mut stereo_16k);
    audio.take(&mut stereo_44k, &mut stereo_16k);
    Ok(audio)
}

/// Computes integrated LUFS and 0.1 s-stepped 3 s short-term LUFS from 44.1 kHz
/// stereo audio.
fn measure_loudness(left: &[f32], right: &[f32]) -> (Vec<f32>, Option<f32>) {
    let Ok(mut meter) = ebur128::EbuR128::new(2, UMX_SR, ebur128::Mode::I | ebur128::Mode::S)
    else {
        return (Vec::new(), None);
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let step_frames = (f32::from(UMX_SR as u16) * CURVE_INTERVAL_SEC).round() as usize;
    let step_frames = step_frames.max(1);
    let mut interleaved = Vec::with_capacity(step_frames * 2);
    let mut short_term = Vec::with_capacity(left.len() / step_frames + 1);

    let mut pos = 0_usize;
    while pos < left.len() {
        let end = (pos + step_frames).min(left.len());
        interleaved.clear();
        for i in pos..end {
            interleaved.push(left[i]);
            interleaved.push(right[i]);
        }
        let _ = meter.add_frames_f32(&interleaved);
        let lufs = meter.loudness_shortterm().ok().filter(|v| v.is_finite());
        #[allow(clippy::cast_possible_truncation)]
        short_term.push(lufs.unwrap_or(-70.0) as f32);
        pos = end;
    }

    #[allow(clippy::cast_possible_truncation)]
    let integrated = meter
        .loudness_global()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v as f32);
    (short_term, integrated)
}

/// Runs the four `umxhq` models one at a time on 20 s / 1 s overlapped STFT
/// chunks, returning `(mix_db, [vocals_db, drums_db, bass_db, other_db])`
/// resampled to 10 Hz (`0.1 s` steps).
fn run_umxhq_stems(
    left: &[f32],
    right: &[f32],
    dur_sec: f64,
    models: &ActivityModelPaths,
    audio_path: &Path,
    on_chunk: &dyn Fn(usize, usize),
) -> Result<(f32, [Vec<f32>; 4]), AudioError> {
    let n_frames = 1 + left.len() / HOP;
    let mut planner = RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N_FFT);
    let mut fft_in = vec![0.0_f32; N_FFT];
    let mut fft_out = fft.make_output_vec();
    let mut fft_scratch = fft.make_scratch_vec();
    let win: Vec<f32> = (0..N_FFT)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * (i as f32) / (N_FFT as f32)).cos()))
        .collect();
    let win_energy: f64 = win.iter().map(|&w| f64::from(w) * f64::from(w)).sum();

    let step = CHUNK_FRAMES - 2 * OVERLAP_FRAMES;
    let mut chunk_buf = vec![0.0_f32; 2 * BINS * CHUNK_FRAMES];
    let mut mix_power = vec![0.0_f64; n_frames];

    let paths = [&models.vocals, &models.drums, &models.bass, &models.other];
    let mut stem_dbs: [Vec<f32>; 4] = std::array::from_fn(|_| Vec::new());
    let total = paths.len() * n_frames.div_ceil(step);
    let mut completed = 0;
    on_chunk(completed, total);

    for (ti, model_path) in paths.iter().enumerate() {
        let mut model = RtenRuntime
            .load_model(model_path)
            .map_err(|err| AudioError::Decode {
                path: audio_path.to_path_buf(),
                message: format!("failed to load {}: {err}", model_path.display()),
            })?;
        let mut stem_power = vec![0.0_f64; n_frames];

        let mut start = 0_usize;
        while start < n_frames {
            let c_start = start.saturating_sub(OVERLAP_FRAMES);
            let c_end = (c_start + CHUNK_FRAMES).min(n_frames);
            fill_chunk_mag(
                left,
                right,
                c_start,
                c_end,
                &win,
                fft.as_ref(),
                &mut fft_in,
                &mut fft_out,
                &mut fft_scratch,
                &mut chunk_buf,
            );
            let keep_l = start - c_start;
            let keep_len = step.min(n_frames - start);
            let keep_r = keep_l + keep_len;

            if ti == 0 {
                let mp = parseval_frame_power(&chunk_buf, keep_l, keep_r, win_energy);
                mix_power[start..start + keep_len].copy_from_slice(&mp);
            }

            let input = Tensor {
                shape: vec![1, 2, BINS, CHUNK_FRAMES],
                data: chunk_buf.clone(),
            };
            let outputs = model
                .run(&[("mag_spec", &input)])
                .map_err(|err| AudioError::Decode {
                    path: audio_path.to_path_buf(),
                    message: format!("umxhq inference failed: {err}"),
                })?;
            let est = outputs.get("stem_mag").ok_or_else(|| AudioError::Decode {
                path: audio_path.to_path_buf(),
                message: "umxhq output missing stem_mag".into(),
            })?;
            let sp = parseval_frame_power(&est.data, keep_l, keep_r, win_energy);
            stem_power[start..start + keep_len].copy_from_slice(&sp);

            start += step;
            completed += 1;
            on_chunk(completed, total);
        }

        stem_dbs[ti] = resample_power_to_db(&stem_power, dur_sec);
    }

    let mix_mean = mix_power.iter().sum::<f64>() / (mix_power.len().max(1) as f64);
    #[allow(clippy::cast_possible_truncation)]
    let mix_db = db_f64(mix_mean) as f32;
    Ok((mix_db, stem_dbs))
}

/// Runs `yamnet.onnx` in 30 s chunks on 16 kHz mono audio and returns vocal
/// log-probability (`10 * log10(prob)`) interpolated to 10 Hz (`0.1 s` steps).
fn run_yamnet_vocals(
    mono16: &[f32],
    dur_sec: f64,
    model_path: &Path,
    audio_path: &Path,
) -> Result<Vec<f32>, AudioError> {
    let mut model = RtenRuntime
        .load_model(model_path)
        .map_err(|err| AudioError::Decode {
            path: audio_path.to_path_buf(),
            message: format!("failed to load {}: {err}", model_path.display()),
        })?;

    let mut patch_times = Vec::new();
    let mut patch_probs = Vec::new();

    let mut offset = 0_usize;
    while offset < mono16.len() {
        let end = (offset + YAMNET_CHUNK_SAMPLES).min(mono16.len());
        let mut chunk = mono16[offset..end].to_vec();
        // YAMNet needs at least 0.975 s (15,600 samples) to emit one patch.
        if chunk.len() < YAMNET_SR as usize {
            chunk.resize(YAMNET_SR as usize, 0.0);
        }
        let input = Tensor {
            shape: vec![chunk.len()],
            data: chunk,
        };
        let outputs = model
            .run(&[("waveform", &input)])
            .map_err(|err| AudioError::Decode {
                path: audio_path.to_path_buf(),
                message: format!("yamnet inference failed: {err}"),
            })?;
        let scores = outputs.get("output_0").ok_or_else(|| AudioError::Decode {
            path: audio_path.to_path_buf(),
            message: "yamnet output missing output_0".into(),
        })?;
        let n_patches = scores.data.len() / YAMNET_NUM_CLASSES;
        let chunk_t0 = (offset as f64) / f64::from(YAMNET_SR);
        for p in 0..n_patches {
            let row = &scores.data[p * YAMNET_NUM_CLASSES..(p + 1) * YAMNET_NUM_CLASSES];
            let sum: f32 = YAMNET_VOCAL_INDICES
                .iter()
                .filter_map(|&idx| row.get(idx).copied())
                .sum();
            patch_times.push(chunk_t0 + YAMNET_PATCH_HOP_SEC * ((p + 1) as f64));
            patch_probs.push(sum.clamp(1e-6, 1.0));
        }
        offset = end;
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n_out = (dur_sec / f64::from(CURVE_INTERVAL_SEC)).floor().max(1.0) as usize;
    let mut out = Vec::with_capacity(n_out);
    for i in 0..n_out {
        let t = ((i as f64) + 0.5) * f64::from(CURVE_INTERVAL_SEC);
        let prob = interp_1d(&patch_times, &patch_probs, t);
        out.push(10.0 * prob.max(1e-6).log10());
    }
    Ok(out)
}

fn reflect_index(idx: isize, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let max = (len - 1).cast_signed();
    let mut i = idx;
    while i < 0 || i > max {
        if i < 0 {
            i = -i;
        }
        if i > max {
            i = 2 * max - i;
        }
    }
    i.cast_unsigned()
}

#[allow(clippy::too_many_arguments)]
fn fill_chunk_mag(
    left: &[f32],
    right: &[f32],
    c_start: usize,
    c_end: usize,
    win: &[f32],
    fft: &dyn realfft::RealToComplex<f32>,
    fft_in: &mut [f32],
    fft_out: &mut [realfft::num_complex::Complex<f32>],
    fft_scratch: &mut [realfft::num_complex::Complex<f32>],
    buf: &mut [f32],
) {
    buf.fill(0.0);
    let pad = (N_FFT / 2).cast_signed();
    let channels = [left, right];
    for (ch_idx, samples) in channels.iter().enumerate() {
        let ch_offset = ch_idx * BINS * CHUNK_FRAMES;
        for f in c_start..c_end {
            let local_f = f - c_start;
            let center = (f * HOP).cast_signed() - pad;
            for (k, &w) in win.iter().enumerate() {
                let s_idx = reflect_index(center + k.cast_signed(), samples.len());
                fft_in[k] = samples[s_idx] * w;
            }
            if fft
                .process_with_scratch(fft_in, fft_out, fft_scratch)
                .is_ok()
            {
                for (bin, c) in fft_out.iter().enumerate() {
                    let mag = c.re.hypot(c.im);
                    buf[ch_offset + bin * CHUNK_FRAMES + local_f] = mag;
                }
            }
        }
    }
}

fn parseval_frame_power(mag: &[f32], keep_l: usize, keep_r: usize, win_energy: f64) -> Vec<f64> {
    let denom = (N_FFT as f64) * win_energy;
    let mut out = vec![0.0_f64; keep_r - keep_l];
    for ch in 0..2 {
        let ch_off = ch * BINS * CHUNK_FRAMES;
        for (idx, f) in (keep_l..keep_r).enumerate() {
            let dc = f64::from(mag[ch_off + f]);
            let nyq = f64::from(mag[ch_off + (BINS - 1) * CHUNK_FRAMES + f]);
            let mut inner = 0.0_f64;
            for bin in 1..(BINS - 1) {
                let v = f64::from(mag[ch_off + bin * CHUNK_FRAMES + f]);
                inner += v * v;
            }
            out[idx] += (dc * dc + nyq * nyq + 2.0 * inner) / (2.0 * denom);
        }
    }
    out
}

fn resample_power_to_db(frame_p: &[f64], dur_sec: f64) -> Vec<f32> {
    let interval = f64::from(CURVE_INTERVAL_SEC);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n_out = (dur_sec / interval).floor().max(1.0) as usize;
    let mut sums = vec![0.0_f64; n_out];
    let mut counts = vec![0_u32; n_out];
    let frame_dt = (HOP as f64) / f64::from(UMX_SR);
    for (f, &p) in frame_p.iter().enumerate() {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let bin = (((f as f64) * frame_dt / interval).floor() as usize).min(n_out - 1);
        sums[bin] += p;
        counts[bin] += 1;
    }
    sums.into_iter()
        .zip(counts)
        .map(|(s, c)| {
            #[allow(clippy::cast_possible_truncation)]
            let db = db_f64(s / f64::from(c.max(1))) as f32;
            db
        })
        .collect()
}

fn db_f64(x: f64) -> f64 {
    10.0 * x.max(1e-12).log10()
}

fn interp_1d(xs: &[f64], ys: &[f32], x: f64) -> f32 {
    if xs.is_empty() || ys.is_empty() {
        return 1e-6;
    }
    if x <= xs[0] {
        return ys[0];
    }
    let last = xs.len() - 1;
    if x >= xs[last] {
        return ys[last];
    }
    let idx = xs.partition_point(|&v| v < x);
    let x0 = xs[idx - 1];
    let x1 = xs[idx];
    let span = (x1 - x0).max(1e-9);
    #[allow(clippy::cast_possible_truncation)]
    let frac = ((x - x0) / span) as f32;
    ys[idx - 1] + frac * (ys[idx] - ys[idx - 1])
}

/// Maps a calibrated relative-dB reading to `0.0..=1.0`, centered at `0.5`
/// when `db == mid_db` with a 20 dB dynamic range (`[mid_db - 10, mid_db + 10]`).
pub fn db_to_activity(db: f32, mid_db: f32) -> f32 {
    ((db - (mid_db - 10.0)) / 20.0).clamp(0.0, 1.0)
}

/// Converts a normalized `0.0..=1.0` activity curve into hysteresis-smoothed
/// active spans, merging gaps shorter than `min_gap_sec` and dropping blips
/// shorter than `min_dur_sec`.
pub fn extract_spans(
    levels: &[f32],
    interval_sec: f32,
    on_thr: f32,
    off_thr: f32,
    min_gap_sec: f32,
    min_dur_sec: f32,
) -> Vec<TimeRange> {
    if levels.is_empty() || interval_sec <= 0.0 {
        return Vec::new();
    }
    let mut raw: Vec<TimeRange> = Vec::new();
    let mut active_start: Option<usize> = None;
    for (i, &val) in levels.iter().enumerate() {
        match active_start {
            None if val >= on_thr => active_start = Some(i),
            Some(start) if val < off_thr => {
                raw.push(TimeRange {
                    start_sec: (start as f32) * interval_sec,
                    end_sec: (i as f32) * interval_sec,
                });
                active_start = None;
            }
            _ => {}
        }
    }
    if let Some(start) = active_start {
        raw.push(TimeRange {
            start_sec: (start as f32) * interval_sec,
            end_sec: (levels.len() as f32) * interval_sec,
        });
    }

    let mut merged: Vec<TimeRange> = Vec::with_capacity(raw.len());
    for span in raw {
        if let Some(prev) = merged.last_mut()
            && span.start_sec - prev.end_sec < min_gap_sec
        {
            prev.end_sec = span.end_sec;
            continue;
        }
        merged.push(span);
    }
    merged.retain(|s| s.end_sec - s.start_sec >= min_dur_sec);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_to_activity_centers_at_half() {
        assert!((db_to_activity(-22.0, -22.0) - 0.5).abs() < 1e-6);
        assert!(db_to_activity(-32.0, -22.0).abs() < 1e-6);
        assert!((db_to_activity(-12.0, -22.0) - 1.0).abs() < 1e-6);
        assert!(db_to_activity(-90.0, -22.0).abs() < 1e-6);
        assert!((db_to_activity(0.0, -22.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn splitting_by_block_matches_resampling_the_whole_track() {
        use overtone_testkit::{Fixture, Signal, write_fixture};

        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("mix.wav");
        let signal = Signal {
            sample_rate: 48_000,
            ..Signal::noise(15_000.0)
        };
        write_fixture(&path, &signal, Fixture::Wav { bits: 16 }).expect("fixture");
        let audio = decode_for_activity(&path).expect("decode");

        let mut decoder = Decoder::open(&path).expect("open");
        let mut stereo = Vec::new();
        while let Some(block) = decoder.next_block().expect("block") {
            downmix_to_stereo(block.samples, block.channels, &mut stereo);
        }
        let whole = |rate| {
            let mut resampler = StereoResampler::new(48_000, rate);
            let mut out = Vec::new();
            resampler.push(&stereo, &mut out);
            resampler.finish(&mut out);
            out
        };
        let at_44k = whole(UMX_SR);
        let left: Vec<f32> = at_44k.iter().step_by(2).copied().collect();
        let right: Vec<f32> = at_44k.iter().skip(1).step_by(2).copied().collect();
        let mono: Vec<f32> = whole(YAMNET_SR)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[l, r]| f32::midpoint(l, r))
            .collect();
        assert!(!left.is_empty());
        assert!(
            audio.left == left && audio.right == right,
            "44.1 kHz stereo"
        );
        assert!(audio.mono16 == mono, "16 kHz mono");
    }

    #[test]
    fn extract_spans_applies_hysteresis_gap_merge_and_min_duration() {
        // 0.1 s steps:
        // 0..2: silent
        // 2..8: active (drops briefly to 0.40 at 4, stays on via hysteresis)
        // 8..10: 0.2 s gap (< 0.5 s min_gap -> merged with next)
        // 10..15: active
        // 15..25: silent (1.0 s gap)
        // 25..27: 0.2 s blip (< 0.4 s min_dur -> dropped)
        let mut levels = vec![0.1_f32; 30];
        for v in &mut levels[2..8] {
            *v = 0.7;
        }
        levels[4] = 0.40;
        for v in &mut levels[10..15] {
            *v = 0.65;
        }
        levels[25] = 0.8;
        levels[26] = 0.8;

        let spans = extract_spans(&levels, 0.1, 0.5, 0.35, 0.5, 0.4);
        assert_eq!(spans.len(), 1, "got {spans:?}");
        assert!((spans[0].start_sec - 0.2).abs() < 1e-5);
        assert!((spans[0].end_sec - 1.5).abs() < 1e-5);
    }

    #[test]
    fn interp_1d_interpolates_and_clamps() {
        let xs = [1.0, 3.0, 5.0];
        let ys = [0.2_f32, 0.6, 0.4];
        assert!((interp_1d(&xs, &ys, 0.0) - 0.2).abs() < 1e-6);
        assert!((interp_1d(&xs, &ys, 2.0) - 0.4).abs() < 1e-6);
        assert!((interp_1d(&xs, &ys, 4.0) - 0.5).abs() < 1e-6);
        assert!((interp_1d(&xs, &ys, 9.0) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn models_cached_is_false_for_empty_dir() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        // Ignore env override only if unset in test env.
        if std::env::var_os("OVERTONE_ACTIVITY_MODELS_DIR").is_none() {
            assert!(!models_cached(dir.path()));
        }
    }
}
