//! Prototype: chunked Open-Unmix `umxhq` 20 Hz instrument activity via `rten`
//! (no Python, no PyTorch, no ISTFT).
//!
//! Usage:
//!   cargo build --release -p overtone-audio --example umx_rten_bench
//!   umx_rten_bench <audio_path> <onnx_dir> [output.json]
//!
//! Loads one stem model at a time from `<onnx_dir>/umxhq_{vocals,drums,bass,other}.onnx`
//! and streams fixed 430-frame (~10 s) STFT magnitude chunks with 86-frame (~2 s)
//! overlap on each side, reducing each stem directly to 20 Hz power via Parseval's
//! theorem without running ISTFT.

use std::f32::consts::PI;
use std::path::Path;
use std::time::Instant;

use beat_this::{Model, RtenRuntime, Runtime, Tensor};
use overtone_audio::analysis::decode::Decoder;
use realfft::RealFftPlanner;

const N_FFT: usize = 4096;
const HOP: usize = 1024;
const BINS: usize = N_FFT / 2 + 1; // 2049
const CHUNK_FRAMES: usize = 430; // ~10.0 s at 44.1 kHz
const OVERLAP_FRAMES: usize = 86; // ~2.0 s each side
const TARGETS: [&str; 4] = ["vocals", "drums", "bass", "other"];

fn decode_stereo(path: &Path) -> Result<(Vec<f32>, Vec<f32>, u32), Box<dyn std::error::Error>> {
    let mut dec = Decoder::open(path)?;
    let sr = dec.info().sample_rate_hz;
    let mut left = Vec::new();
    let mut right = Vec::new();
    while let Some(block) = dec.next_block()? {
        let ch = block.channels.max(1);
        if ch == 1 {
            left.extend_from_slice(&block.samples);
            right.extend_from_slice(&block.samples);
        } else {
            for frame in block.samples.chunks_exact(ch) {
                left.push(frame[0]);
                right.push(frame[1]);
            }
        }
    }
    Ok((left, right, sr))
}

fn reflect_index(idx: isize, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let max = (len - 1) as isize;
    let mut i = idx;
    while i < 0 || i > max {
        if i < 0 {
            i = -i;
        }
        if i > max {
            i = 2 * max - i;
        }
    }
    i as usize
}

/// Computes STFT magnitudes for `[c_start..c_end]` frames into `buf` of shape
/// `(1, 2, BINS, CHUNK_FRAMES)` (zero-padded beyond `c_end - c_start`).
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
    let pad = (N_FFT / 2) as isize;
    let channels = [left, right];
    for (ch_idx, samples) in channels.iter().enumerate() {
        let ch_offset = ch_idx * BINS * CHUNK_FRAMES;
        for f in c_start..c_end {
            let local_f = f - c_start;
            let center = (f * HOP) as isize - pad;
            for (k, &w) in win.iter().enumerate() {
                let s_idx = reflect_index(center + k as isize, samples.len());
                fft_in[k] = samples[s_idx] * w;
            }
            fft.process_with_scratch(fft_in, fft_out, fft_scratch)
                .expect("fft");
            for (bin, c) in fft_out.iter().enumerate() {
                let mag = (c.re * c.re + c.im * c.im).sqrt();
                buf[ch_offset + bin * CHUNK_FRAMES + local_f] = mag;
            }
        }
    }
}

/// Parseval frame power (mono average of L and R) for frames `keep_l..keep_r`
/// from a `(1, 2, BINS, CHUNK_FRAMES)` magnitude buffer.
fn parseval_frame_power(
    mag: &[f32],
    keep_l: usize,
    keep_r: usize,
    win_energy: f64,
) -> Vec<f64> {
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

fn resample_to_20hz(frame_p: &[f64], sr: u32, dur_sec: f64) -> Vec<f64> {
    let n20 = (dur_sec * 20.0).floor().max(1.0) as usize;
    let mut sums = vec![0.0_f64; n20];
    let mut counts = vec![0_u32; n20];
    let frame_dt = (HOP as f64) / f64::from(sr);
    for (f, &p) in frame_p.iter().enumerate() {
        let bin = (((f as f64) * frame_dt * 20.0).floor() as usize).min(n20 - 1);
        sums[bin] += p;
        counts[bin] += 1;
    }
    sums.into_iter()
        .zip(counts)
        .map(|(s, c)| s / f64::from(c.max(1)))
        .collect()
}

fn db(x: f64) -> f64 {
    10.0 * x.max(1e-12).log10()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let audio_path = args.next().ok_or("usage: umx_rten_bench <audio> <onnx_dir> [out.json]")?;
    let onnx_dir = args.next().ok_or("missing <onnx_dir>")?;
    let out_json = args.next();

    let t0 = Instant::now();
    let (left, right, sr) = decode_stereo(Path::new(&audio_path))?;
    let dur_sec = (left.len() as f64) / f64::from(sr);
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
    let mut results = serde_json::Map::new();

    for (ti, target) in TARGETS.iter().enumerate() {
        let model_path = Path::new(&onnx_dir).join(format!("umxhq_{target}.onnx"));
        let mut model = RtenRuntime.load_model(&model_path)?;
        let mut stem_power = vec![0.0_f64; n_frames];

        let mut start = 0_usize;
        while start < n_frames {
            let c_start = start.saturating_sub(OVERLAP_FRAMES);
            let c_end = (c_start + CHUNK_FRAMES).min(n_frames);
            fill_chunk_mag(
                &left,
                &right,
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
            let outputs = model.run(&[("mag_spec", &input)])?;
            let est = &outputs["stem_mag"];
            let sp = parseval_frame_power(&est.data, keep_l, keep_r, win_energy);
            stem_power[start..start + keep_len].copy_from_slice(&sp);

            start += step;
        }

        let mix_mean = mix_power.iter().sum::<f64>() / (mix_power.len().max(1) as f64);
        let mix_db = db(mix_mean);
        let p20: Vec<f64> = resample_to_20hz(&stem_power, sr, dur_sec)
            .into_iter()
            .map(|p| db(p) - mix_db)
            .collect();
        results.insert((*target).to_owned(), serde_json::json!(p20));
        // `model` drops here so only one stem model is in memory at a time.
    }

    let elapsed = t0.elapsed().as_secs_f64();
    eprintln!(
        "done: dur={dur_sec:.1}s wall={elapsed:.2}s ({:.1}x realtime)",
        dur_sec / elapsed
    );
    if let Some(path) = out_json {
        std::fs::write(path, serde_json::to_string(&results)?)?;
    }
    Ok(())
}
