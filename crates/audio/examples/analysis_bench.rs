//! Wall time of one analysis pass per file, single-threaded: without a
//! spectrogram, with one, and re-rendering one while keeping the stored
//! loudness. Also records the loudness each pass measured, so runs from
//! different builds can be compared value for value.
//!
//! `cargo run --release -p overtone-audio --example analysis_bench -- <list> [results.tsv]`
//!
//! `<list>` holds one audio file path per line. Each file is analyzed once
//! untimed to warm the page cache, then timed. The optional TSV gets one
//! row per file: path, integrated LUFS, loudness range, true peak, sample
//! peak, verdict.
use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use overtone_audio::analysis::{AnalysisOptions, SpectrogramOptions, analyze};

fn main() {
    let mut args = std::env::args().skip(1);
    let list = args.next().expect("file list");
    let out = args.next();
    let files: Vec<String> = std::fs::read_to_string(list)
        .expect("read list")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect();
    let scratch = tempfile::TempDir::new().expect("tempdir");

    let mut rows = String::new();
    let (mut plain, mut with_image, mut image_only, mut audio_ms) = (0.0, 0.0, 0.0, 0_u64);
    for (i, file) in files.iter().enumerate() {
        let path = Path::new(file);
        let options = AnalysisOptions::default();
        let _ = analyze(path, &options);

        let start = Instant::now();
        let Ok(analysis) = analyze(path, &options) else {
            eprintln!("skipped {file}");
            continue;
        };
        plain += start.elapsed().as_secs_f64();
        audio_ms += analysis.duration_ms;

        let png = scratch.path().join(format!("{i}.png"));
        let image = AnalysisOptions {
            spectrogram: Some(SpectrogramOptions::new(png)),
            ..AnalysisOptions::default()
        };
        let start = Instant::now();
        analyze(path, &image).expect("analyze with spectrogram");
        with_image += start.elapsed().as_secs_f64();

        let rerender = AnalysisOptions {
            skip_loudness: true,
            ..image
        };
        let start = Instant::now();
        analyze(path, &rerender).expect("re-render");
        image_only += start.elapsed().as_secs_f64();

        let l = &analysis.loudness;
        let _ = writeln!(
            rows,
            "{file}\t{:?}\t{:?}\t{:?}\t{:?}\t{:?}",
            l.integrated_lufs,
            l.loudness_range_lu,
            l.true_peak_dbtp,
            l.sample_peak_dbfs,
            analysis.report.verdict
        );
    }
    println!(
        "{} files, {:.0} min of audio | analysis {plain:.2} s | with spectrogram {with_image:.2} s \
         | spectrogram re-render, loudness kept {image_only:.2} s",
        files.len(),
        audio_ms as f64 / 60_000.0
    );
    if let Some(out) = out {
        std::fs::write(out, rows).expect("write results");
    }
}
