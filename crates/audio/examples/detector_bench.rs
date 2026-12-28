//! Scores files for the lossless detector benchmark, the way `audit` does
//! (with the trained model and the ffmpeg fallback). Orchestrated by
//! `scripts/detector_bench.py`; see
//! `engineering/spikes/lossless-detector-benchmark.md`.
//!
//! ```text
//! cargo run --release -p overtone-audio --example detector_bench -- score <list> <out.jsonl> <records> [threads]
//! cargo run --release -p overtone-audio --example detector_bench -- rejudge <records>...
//! ```
//!
//! `<list>` holds one `id<TAB>path` line per file. `score` writes one JSON
//! object per file to `<out.jsonl>` and saves what the verdict rules saw to
//! `<records>`. `rejudge` runs today's rules over saved records, without
//! reading any audio, and prints one JSON object per file.
//!
//! Audio files are only read.

use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use overtone_audio::analysis::record::SpectralRecord;
use overtone_audio::analysis::{ANALYZER_VERSION, Analysis, AnalysisOptions, WallKind, analyze};
use overtone_ffmpeg::Ffmpeg;
use overtone_model::QualityReport;
use rayon::prelude::*;
use serde_json::{Value, json};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("score") if args.len() >= 4 => score(
            Path::new(&args[1]),
            Path::new(&args[2]),
            Path::new(&args[3]),
            args.get(4).map_or(Ok(4), |t| t.parse())?,
        ),
        Some("rejudge") if args.len() >= 2 => rejudge(&args[1..]),
        _ => anyhow::bail!(
            "usage: detector_bench score <list> <out> <records> [threads] | rejudge <records>..."
        ),
    }
}

fn score(list: &Path, out: &Path, records: &Path, threads: usize) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(list)?;
    let jobs: Vec<(&str, &str)> = text
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect();
    let options = AnalysisOptions {
        fallback: Ffmpeg::locate().ok(),
        model: true,
        skip_loudness: true,
        ..AnalysisOptions::default()
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.clamp(1, 4))
        .build()?;
    let results: Vec<(Value, Vec<u8>)> = pool.install(|| {
        jobs.par_iter()
            .map(|&(id, path)| {
                let start = Instant::now();
                match analyze(Path::new(path), &options) {
                    Ok(analysis) => {
                        let mut row = describe(id, &analysis);
                        row["ms"] = json!(u64::try_from(start.elapsed().as_millis()).ok());
                        let mut bytes = Vec::new();
                        // Writing to memory can't fail for records this size.
                        let _ = SpectralRecord::new(&analysis).write(id, &mut bytes);
                        (row, bytes)
                    }
                    Err(error) => (
                        json!({
                            "id": id,
                            "analyzer_version": ANALYZER_VERSION,
                            "verdict": "unchecked",
                            "error": error.to_string(),
                        }),
                        Vec::new(),
                    ),
                }
            })
            .collect()
    });
    let mut rows = BufWriter::new(File::create(out)?);
    let mut saved = BufWriter::new(File::create(records)?);
    for (row, bytes) in results {
        writeln!(rows, "{row}")?;
        saved.write_all(&bytes)?;
    }
    rows.flush()?;
    saved.flush()?;
    Ok(())
}

fn rejudge(files: &[String]) -> anyhow::Result<()> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    for file in files {
        let mut input = BufReader::new(File::open(file)?);
        while let Some((id, record)) = SpectralRecord::read(&mut input)? {
            let mut row = report_row(&id, &record.rejudge());
            row["rejudged"] = json!(true);
            writeln!(out, "{row}")?;
        }
    }
    out.flush()?;
    Ok(())
}

fn report_row(id: &str, report: &QualityReport) -> Value {
    json!({
        "id": id,
        "analyzer_version": report.analyzer_version,
        "verdict": report.verdict,
        "spectral_verdict": report.spectral_verdict,
        "confidence": report.confidence,
        "cutoff_hz": report.cutoff_hz,
        "reason": report.reason,
        "model": report.model.as_ref().map(|model| json!({
            "p": model.transcode_probability,
            "encoder": model.encoder,
            "kbps": model.bitrate_kbps,
        })),
    })
}

fn describe(id: &str, analysis: &Analysis) -> Value {
    let mut row = report_row(id, &analysis.report);
    let features = &analysis.features;
    row["format"] = json!(analysis.stream.format);
    row["sample_rate"] = json!(analysis.sample_rate_hz);
    row["bitrate_kbps"] = json!(features.bitrate_kbps);
    row["lame_lowpass_hz"] = json!(features.lame_lowpass_hz);
    row["wall"] = json!(features.wall.map(|wall| json!({
        "hard": wall.kind == WallKind::Hard,
        "cutoff_hz": wall.cutoff_hz,
        "shelf_end_hz": wall.shelf_end_hz,
        "drop_db": wall.drop_db,
        "steepness": wall.steepness_db_per_oct,
        "floor_spread_db": wall.floor_spread_db,
        "hold_gap_db": wall.hold_gap_db,
        "sporadic_to_hz": wall.sporadic_content_to_hz,
    })));
    row["content_edge_hz"] = json!(features.content_edge_hz);
    row["opus_edge"] = json!(features.opus_edge.map(|edge| json!({
        "edge_hz": edge.edge_hz,
        "step_db": edge.step_db,
        "floor_spread_db": edge.floor_spread_db,
    })));
    row["grid"] = json!(features.frame_grid.found().map(|grid| json!({
        "codec": grid.codec.name(),
        "hits": grid.hits,
        "phase": grid.phase,
        "resampled_to_hz": grid.resampled_to_hz,
    })));
    row["bit_depth"] = json!(analysis.bit_depth.map(|finding| finding.describe()));
    row
}
