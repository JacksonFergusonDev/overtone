//! Compares and times lossprint's two backends: tract (the reference) and
//! the converted Core ML model. macOS only.
//!
//! ```text
//! cargo run --release -p overtone-audio --example lossprint_backends -- compare <dir> [scores.tsv]
//! cargo run --release -p overtone-audio --example lossprint_backends -- time <auto|coreml|tract> <dir> <threads>
//! cargo run --release -p overtone-audio --example lossprint_backends -- window
//! cargo run --release -p overtone-audio --example lossprint_backends -- loop <cpu|gpu|ane|all> <seconds>
//! ```
//!
//! `compare` scores every FLAC, WAV, and AIFF file under `<dir>` with both
//! backends and reports the largest probability difference and the verdicts
//! that flip at 0.5 and 0.9. `time` scores them all on `<threads>` threads
//! with one backend (`auto` is what audits use: Core ML, tract for windows
//! it can't take); run it under `/usr/bin/time -l` for peak memory. `window`
//! times one 14.5 s window on each set of compute units. `loop` scores one
//! window back to back on one set of compute units for `<seconds>`, so a
//! power or utilization monitor has something steady to watch.
//!
//! Files are only read.

#[cfg(target_os = "macos")]
fn main() {
    imp::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("lossprint_backends needs Core ML, so it runs on macOS only");
}

#[cfg(target_os = "macos")]
mod imp {
    use std::fmt::Write as _;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use overtone_audio::analysis::second_opinion::{self, Backend, coreml};
    use overtone_coreml::ComputeUnits;
    use overtone_model::ModelOpinion;
    use rayon::prelude::*;

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match args.first().map(String::as_str) {
            Some("compare") => compare(Path::new(&args[1]), args.get(2).map(PathBuf::from)),
            Some("time") => time(
                &args[1],
                Path::new(&args[2]),
                args[3].parse().expect("threads"),
            ),
            Some("window") => window(None),
            Some("loop") => spin(&args[1], args[2].parse().expect("seconds")),
            Some("window-model") => window(Some(&(
                PathBuf::from(&args[1]),
                args[2].parse().expect("frames"),
            ))),
            _ => panic!("usage: lossprint_backends compare|time|window ..."),
        }
    }

    fn lossless(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = walkdir::WalkDir::new(dir)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .map(walkdir::DirEntry::into_path)
            .filter(|path| {
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ["flac", "wav", "aif", "aiff"].contains(&ext.to_ascii_lowercase().as_str())
                    })
            })
            .collect();
        files.sort();
        files
    }

    fn compare(dir: &Path, out: Option<PathBuf>) {
        let files = lossless(dir);
        let rows: Vec<(PathBuf, Option<ModelOpinion>, Option<ModelOpinion>)> = files
            .par_iter()
            .map(|path| {
                (
                    path.clone(),
                    second_opinion::score_with(path, Backend::Tract),
                    second_opinion::score_with(path, Backend::CoreMl),
                )
            })
            .collect();
        let mut tsv = String::from(
            "path\ttract_p\tcoreml_p\ttract_codec\tcoreml_codec\ttract_kbps\tcoreml_kbps\n",
        );
        let (mut both, mut tract_only, mut neither) = (0, 0, 0);
        let mut worst = (0.0_f32, PathBuf::new());
        let mut sum_diff = 0.0_f32;
        let mut flips = Vec::new();
        let mut codec_changes = 0;
        let mut worst_kbps = 0.0_f32;
        for (path, tract, coreml) in &rows {
            let field = |o: &Option<ModelOpinion>, f: &dyn Fn(&ModelOpinion) -> String| {
                o.as_ref().map_or_else(String::new, f)
            };
            let _ = writeln!(
                tsv,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                path.display(),
                field(tract, &|o| o.transcode_probability.to_string()),
                field(coreml, &|o| o.transcode_probability.to_string()),
                field(tract, &|o| o
                    .encoder
                    .as_ref()
                    .map_or_else(String::new, ToString::to_string)),
                field(coreml, &|o| o
                    .encoder
                    .as_ref()
                    .map_or_else(String::new, ToString::to_string)),
                field(tract, &|o| o
                    .bitrate_kbps
                    .map_or_else(String::new, |k| k.to_string())),
                field(coreml, &|o| o
                    .bitrate_kbps
                    .map_or_else(String::new, |k| k.to_string())),
            );
            match (tract, coreml) {
                (Some(t), Some(c)) => {
                    both += 1;
                    let diff = (t.transcode_probability - c.transcode_probability).abs();
                    sum_diff += diff;
                    if diff > worst.0 {
                        worst = (diff, path.clone());
                    }
                    for threshold in [0.5, 0.9] {
                        if (t.transcode_probability >= threshold)
                            != (c.transcode_probability >= threshold)
                        {
                            flips.push((
                                threshold,
                                path.clone(),
                                t.transcode_probability,
                                c.transcode_probability,
                            ));
                        }
                    }
                    if t.encoder.is_some() && c.encoder.is_some() && t.encoder != c.encoder {
                        codec_changes += 1;
                    }
                    if let (Some(a), Some(b)) = (t.bitrate_kbps, c.bitrate_kbps) {
                        worst_kbps = worst_kbps.max((b / a - 1.0).abs());
                    }
                }
                (Some(_), None) => tract_only += 1,
                (None, None) => neither += 1,
                (None, Some(_)) => {
                    panic!("Core ML scored a file tract couldn't: {}", path.display())
                }
            }
        }
        println!("{} lossless files under {}", files.len(), dir.display());
        println!(
            "scored by both: {both}; tract only (Core ML can't take the windows): {tract_only}; neither: {neither}"
        );
        println!(
            "largest probability difference: {:.5} ({}); mean {:.5}",
            worst.0,
            worst.1.display(),
            sum_diff / both.max(1) as f32
        );
        println!(
            "largest bitrate difference among transcodes: {:.2}%",
            worst_kbps * 100.0
        );
        println!("most likely codec changed on {codec_changes} transcodes");
        println!("verdict flips: {}", flips.len());
        for (threshold, path, t, c) in &flips {
            println!(
                "  at {threshold}: tract {t:.4}, Core ML {c:.4}: {}",
                path.display()
            );
        }
        if let Some(out) = out {
            std::fs::write(&out, tsv).expect("write TSV");
            println!("scores written to {}", out.display());
        }
    }

    fn time(backend: &str, dir: &Path, threads: usize) {
        let files = lossless(dir);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("pool");
        // Load the model before the clock starts; audits pay this once.
        if backend != "tract" {
            assert!(coreml::models().is_some(), "Core ML model didn't load");
        }
        let scored = AtomicUsize::new(0);
        let start = Instant::now();
        pool.install(|| {
            files.par_iter().for_each(|path| {
                let opinion = match backend {
                    "auto" => second_opinion::score(path),
                    "coreml" => second_opinion::score_with(path, Backend::CoreMl),
                    "tract" => second_opinion::score_with(path, Backend::Tract),
                    other => panic!("unknown backend {other}"),
                };
                if opinion.is_some() {
                    scored.fetch_add(1, Ordering::Relaxed);
                }
            });
        });
        let elapsed = start.elapsed();
        let scored = scored.into_inner();
        println!(
            "{backend} on {threads} threads: {scored} of {} files in {:.1} s, {:.0} ms per scored file",
            files.len(),
            elapsed.as_secs_f64(),
            elapsed.as_secs_f64() * 1000.0 / scored.max(1) as f64
        );
    }

    /// Times the embedded model, or the compiled model at `path` on its one
    /// frame count.
    fn spin(units: &str, seconds: f64) {
        let units = match units {
            "cpu" => ComputeUnits::CpuOnly,
            "gpu" => ComputeUnits::CpuAndGpu,
            "ane" => ComputeUnits::CpuAndNeuralEngine,
            "all" => ComputeUnits::All,
            other => panic!("unknown compute units {other}"),
        };
        let frames = coreml::FRAME_COUNTS[0];
        let input: Vec<f32> = (0..4 * 1024 * frames)
            .map(|i| -1.2 + 0.3 * ((i * 7919 % 1000) as f32 / 1000.0))
            .collect();
        let models = coreml::load(units).expect("load");
        let model = models.get(frames).expect("frame count");
        let start = Instant::now();
        let mut windows = 0_u64;
        while start.elapsed().as_secs_f64() < seconds {
            coreml::run_model(model, &input, frames).expect("run");
            windows += 1;
        }
        println!(
            "{units:?}: {windows} windows in {seconds} s ({:.2} ms each)",
            seconds * 1000.0 / windows as f64
        );
    }

    fn window(path: Option<&(PathBuf, usize)>) {
        let counts = path.map_or(coreml::FRAME_COUNTS.to_vec(), |(_, f)| vec![*f]);
        for frames in counts {
            // A plausible spectrogram level; the network's cost doesn't depend on it.
            let input: Vec<f32> = (0..4 * 1024 * frames)
                .map(|i| -1.2 + 0.3 * ((i * 7919 % 1000) as f32 / 1000.0))
                .collect();
            for units in [
                ComputeUnits::CpuOnly,
                ComputeUnits::CpuAndGpu,
                ComputeUnits::CpuAndNeuralEngine,
                ComputeUnits::All,
            ] {
                let custom;
                let models;
                let model = if let Some((path, _)) = path {
                    custom = overtone_coreml::Model::load(path, units).expect("load");
                    &custom
                } else {
                    models = coreml::load(units).expect("load");
                    models.get(frames).expect("frame count")
                };
                let mut times: Vec<Duration> = Vec::new();
                let mut p = 0.0;
                for run in 0..55 {
                    let start = Instant::now();
                    p = coreml::run_model(model, &input, frames)
                        .expect("run")
                        .transcode_probability();
                    if run >= 5 {
                        times.push(start.elapsed());
                    }
                }
                times.sort();
                println!(
                    "{frames} frames, {units:?}: median {:.2} ms per window (p = {p:.4})",
                    times[times.len() / 2].as_secs_f64() * 1000.0
                );
            }
        }
    }
}
