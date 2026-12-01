//! Frame-grid search results per file, for calibrating
//! `analysis::frame_grid` and the verdict rules that use it.
//!
//! `cargo run --release -p overtone-audio --example frame_grid_survey -- <list> [threads]`
//!
//! `<list>` holds one audio file path per line. Prints one tab-separated
//! row per file: path, verdict, cutoff, audible segments, strongest
//! candidate (codec, phase, confirming segments, zero share at the grid
//! phase and at the controls), whether it counts, and the analysis time.
use std::path::Path;
use std::time::Instant;

use overtone_audio::analysis::frame_grid::FrameGridCheck;
use overtone_audio::analysis::{AnalysisOptions, analyze};
use rayon::prelude::*;

fn main() {
    let mut args = std::env::args().skip(1);
    let list = args.next().expect("file list");
    let threads: usize = args.next().map_or(1, |t| t.parse().expect("threads"));
    let files: Vec<String> = std::fs::read_to_string(list)
        .expect("read list")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .expect("pool");
    let options = AnalysisOptions {
        skip_loudness: true,
        ..AnalysisOptions::default()
    };
    let rows: Vec<String> = pool.install(|| {
        files
            .par_iter()
            .map(|file| {
                let start = Instant::now();
                let Ok(analysis) = analyze(Path::new(file), &options) else {
                    return format!("{file}\terror");
                };
                let seconds = start.elapsed().as_secs_f64();
                let grid = analysis.features.frame_grid;
                let found = grid.found().is_some();
                let detail = match grid {
                    FrameGridCheck::NotRun => "not run".to_owned(),
                    FrameGridCheck::Searched {
                        segments,
                        strongest: None,
                    } => format!("{segments}\tnone"),
                    FrameGridCheck::Searched {
                        segments,
                        strongest: Some(g),
                    } => format!(
                        "{segments}\t{}\t{}\t{}\t{:.4}\t{:.4}\t{found}",
                        g.codec.name(),
                        g.phase,
                        g.hits,
                        g.zero_share,
                        g.control_share
                    ),
                };
                format!(
                    "{file}\t{:?}\t{:.0}\t{detail}\t{seconds:.3}",
                    analysis.report.verdict,
                    analysis.report.cutoff_hz.unwrap_or(0.0)
                )
            })
            .collect()
    });
    for row in rows {
        println!("{row}");
    }
}
