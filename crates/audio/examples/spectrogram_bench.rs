//! Measures spectrogram rendering on a single audio file for one mode per
//! process, so `/usr/bin/time -l` captures exact hardware `instructions
//! retired`, `cycles elapsed`, CPU time, and peak memory footprint without
//! interference from other processes on the machine.
//!
//! Usage:
//!   CARGO_TARGET_DIR=... cargo build --release -p overtone-audio --example spectrogram_bench
//!   /usr/bin/time -l <bin> <baseline|baseline-full|fast> <audio-file> [out.png]

use std::path::Path;
use std::time::Instant;

use overtone_audio::analysis::{AnalysisOptions, SpectrogramOptions, analyze, render_spectrogram};

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().expect("mode: baseline | baseline-full | fast");
    let file = args.next().expect("audio file path");
    let out = args.next();

    let scratch = tempfile::TempDir::new().expect("tempdir");
    let png = match out {
        Some(path) => std::path::PathBuf::from(path),
        None => scratch.path().join("spec.png"),
    };
    let mut spec = SpectrogramOptions::new(png.clone());
    spec.width = 3200;
    spec.height = 1024;

    let start = Instant::now();
    match mode.as_str() {
        "baseline" => {
            // Mirrors `audit::analyze_one` when the track already has a current
            // report (skips loudness and model, but still runs frame_grid,
            // bit_depth, waveform, Welch histograms, and single-threaded FFTs).
            let options = AnalysisOptions {
                spectrogram: Some(spec),
                skip_loudness: true,
                key: false,
                model: false,
                ..AnalysisOptions::default()
            };
            analyze(Path::new(&file), &options).expect("baseline analyze");
        }
        "baseline-full" => {
            // Mirrors `audit::analyze_one` when the track's report is missing
            // or from an older analyzer version (runs loudness + model too).
            let options = AnalysisOptions {
                spectrogram: Some(spec),
                skip_loudness: false,
                key: false,
                model: true,
                ..AnalysisOptions::default()
            };
            analyze(Path::new(&file), &options).expect("baseline-full analyze");
        }
        "fast" => {
            render_spectrogram(Path::new(&file), &spec, None).expect("fast render_spectrogram");
        }
        other => panic!("unknown mode: {other}"),
    }
    let elapsed = start.elapsed();
    let size = std::fs::metadata(&png).map(|m| m.len()).unwrap_or(0);
    println!(
        "mode={mode} wall={:.3}s png_bytes={size} file={file}",
        elapsed.as_secs_f64()
    );
}
