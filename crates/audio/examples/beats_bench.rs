//! Times `Beat This!` beat tracking, for checking which compute units it uses.
//!
//! ```text
//! cargo run --release -p overtone-audio --example beats_bench -- <model_dir> <repeat> <file>...
//! ```
//!
//! `Beat This!` runs on `rten`, a CPU-only runtime, so this is the baseline
//! any Core ML port has to beat. Files are only read.

use std::path::{Path, PathBuf};
use std::time::Instant;

use overtone_audio::analysis::beats::analyze_beat_structure;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let model_dir = PathBuf::from(&args[0]);
    let repeat: usize = args[1].parse().expect("repeat");
    let files: Vec<&Path> = args[2..].iter().map(Path::new).collect();
    let start = Instant::now();
    for round in 0..repeat {
        for file in &files {
            let t = Instant::now();
            let s = analyze_beat_structure(file, &model_dir).expect("analyze");
            println!(
                "round {round} {:>6.2}s  {} beats, model {}  {}",
                t.elapsed().as_secs_f64(),
                s.beats.len(),
                s.model_used,
                file.display()
            );
        }
    }
    println!("total {:.2}s", start.elapsed().as_secs_f64());
}
