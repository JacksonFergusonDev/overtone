//! Compares `Beat This!` small on `rten` (what Overtone ships) with a Core ML
//! conversion of the same network: speed per stage, and how far the beats
//! move. macOS only.
//!
//! ```text
//! cargo run --release -p overtone-audio --example beats_coreml -- \
//!     <model_dir> <model.mlmodelc> <cpu|gpu|ane|all> <repeat> <file>...
//! ```
//!
//! The mel front end stays on `rten` in both runs; only the beat network
//! changes. The Core ML model takes a fixed `[1, 1500, 128]` chunk, so short
//! tail chunks are zero-padded and their outputs cut back. Files are only
//! read.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("beats_coreml needs Core ML, so it runs on macOS only");
}

#[cfg(target_os = "macos")]
fn main() {
    imp::main();
}

#[cfg(target_os = "macos")]
mod imp {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use anyhow::{Result, anyhow};
    use beat_this::{BeatThis, Model, RtenRuntime, Runtime, Tensor};
    use overtone_audio::analysis::decode::Decoder;
    use overtone_coreml::ComputeUnits;

    const CHUNK: usize = 1500;
    const MELS: usize = 128;

    enum Either {
        Rten(Box<<RtenRuntime as Runtime>::Model>),
        CoreMl(overtone_coreml::Model),
    }

    impl Model for Either {
        fn run(&mut self, inputs: &[(&str, &Tensor)]) -> Result<HashMap<String, Tensor>> {
            match self {
                Self::Rten(model) => model.run(inputs),
                Self::CoreMl(model) => {
                    let input = inputs[0].1;
                    let frames = input.shape[1];
                    let mut data = input.data.clone();
                    data.resize(CHUNK * MELS, 0.0);
                    let out = model
                        .predict(
                            "mel_spectrogram",
                            &[1, CHUNK, MELS],
                            &data,
                            &["beat_logits", "downbeat_logits"],
                        )
                        .map_err(|e| anyhow!("{e}"))?;
                    let mut map = HashMap::new();
                    for (name, mut values) in
                        ["beat_logits", "downbeat_logits"].into_iter().zip(out)
                    {
                        values.truncate(frames);
                        map.insert(
                            name.to_string(),
                            Tensor {
                                shape: vec![values.len()],
                                data: values,
                            },
                        );
                    }
                    Ok(map)
                }
            }
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let model_dir = PathBuf::from(&args[0]);
        let coreml = PathBuf::from(&args[1]);
        let units = match args[2].as_str() {
            "cpu" => ComputeUnits::CpuOnly,
            "gpu" => ComputeUnits::CpuAndGpu,
            "ane" => ComputeUnits::CpuAndNeuralEngine,
            "all" => ComputeUnits::All,
            other => panic!("unknown compute units {other}"),
        };
        let repeat: usize = args[3].parse().expect("repeat");
        let mel_path = model_dir.join("mel_spectrogram.onnx");
        let beat_path = model_dir.join("beat_this_small.onnx");

        let mut rten = BeatThis::new(&RtenRuntime, &mel_path, &beat_path).expect("rten models");
        let mut hybrid = BeatThis::from_models(
            Either::Rten(Box::new(RtenRuntime.load_model(&mel_path).expect("mel"))),
            Either::CoreMl(overtone_coreml::Model::load(&coreml, units).expect("coreml")),
        );

        // `BEAT_ONLY=rten|coreml` runs one backend back to back on the first
        // file, so a power monitor has something steady to watch.
        if let Ok(only) = std::env::var("BEAT_ONLY") {
            let (samples, rate) = decode(Path::new(&args[4]));
            let start = std::time::Instant::now();
            for _ in 0..repeat {
                match only.as_str() {
                    "rten" => rten.analyze_audio(&samples, rate).map(drop),
                    _ => hybrid.analyze_audio(&samples, rate).map(drop),
                }
                .expect("analyze");
            }
            println!(
                "{only}: {:.2} s per track",
                start.elapsed().as_secs_f64() / repeat as f64
            );
            return;
        }
        let (mut totals, mut count) = ([0.0_f64; 4], 0);
        let (mut tag_total, mut rten_hits, mut coreml_hits) = (0, 0, 0);
        for file in &args[4..] {
            let (samples, rate) = decode(Path::new(file));
            // Warm up (the first Core ML call compiles for the device).
            hybrid
                .analyze_audio(&samples[..samples.len().min(rate as usize * 40)], rate)
                .ok();
            let a = rten.analyze_audio_timed(&samples, rate).expect("rten");
            let mut times = ([0.0; 3], [0.0; 3]);
            let mut last = None;
            for _ in 0..repeat {
                let r = rten.analyze_audio_timed(&samples, rate).expect("rten");
                let h = hybrid.analyze_audio_timed(&samples, rate).expect("coreml");
                for (i, t) in [r.timing.mel, r.timing.predict, r.timing.decode]
                    .iter()
                    .enumerate()
                {
                    times.0[i] += t.as_secs_f64() / repeat as f64;
                }
                for (i, t) in [h.timing.mel, h.timing.predict, h.timing.decode]
                    .iter()
                    .enumerate()
                {
                    times.1[i] += t.as_secs_f64() / repeat as f64;
                }
                last = Some(h);
            }
            let b = last.expect("ran");
            if std::env::var_os("BEAT_DUMP").is_some() {
                let head = |v: &[f32]| {
                    v.iter()
                        .take(24)
                        .map(|t| format!("{t:.2}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                println!(
                    "  rten beats   : {}\n  coreml beats : {}",
                    head(&a.analysis.beats),
                    head(&b.analysis.beats)
                );
                println!(
                    "  rten downbeats   : {}\n  coreml downbeats : {}",
                    head(&a.analysis.downbeats),
                    head(&b.analysis.downbeats)
                );
            }
            let tag = tag_bpm(Path::new(file));
            let (ra, rb) = (
                overtone_audio::analysis::beats::estimate_bpm(&a.analysis.beats),
                overtone_audio::analysis::beats::estimate_bpm(&b.analysis.beats),
            );
            if let Some(tag) = tag {
                let hit = |x: f32| (x - tag).abs() <= 0.5;
                tag_total += 1;
                rten_hits += usize::from(hit(ra));
                coreml_hits += usize::from(hit(rb));
                println!("  bpm: tag {tag:.1}, rten {ra:.1}, coreml {rb:.1}");
            }
            let (bf, bd) = f_measure(&a.analysis.beats, &b.analysis.beats);
            let (df, dd) = f_measure(&a.analysis.downbeats, &b.analysis.downbeats);
            let logit_diff = a
                .analysis
                .beat_logits
                .iter()
                .zip(&b.analysis.beat_logits)
                .map(|(x, y)| (x - y).abs())
                .fold(0.0_f32, f32::max);
            println!(
                "{file}\n  rten   : mel {:.3}s predict {:.3}s decode {:.3}s | {} beats, {} downbeats\n  coreml : mel {:.3}s predict {:.3}s decode {:.3}s | {} beats, {} downbeats\n  agreement (rten as reference, 70 ms): beat F {bf:.3} (mean offset {bd:.1} ms), downbeat F {df:.3} ({dd:.1} ms), max beat-logit diff {logit_diff:.2}",
                times.0[0],
                times.0[1],
                times.0[2],
                a.analysis.beats.len(),
                a.analysis.downbeats.len(),
                times.1[0],
                times.1[1],
                times.1[2],
                b.analysis.beats.len(),
                b.analysis.downbeats.len(),
            );
            totals[0] += times.0[1];
            totals[1] += times.1[1];
            totals[2] += bf;
            totals[3] += df;
            count += 1;
        }
        println!(
            "BPM within 0.5 of the file's tag ({tag_total} files with one): rten {rten_hits}, coreml {coreml_hits}"
        );
        println!(
            "mean predict: rten {:.3}s, coreml {:.3}s ({:.1}x); mean beat F {:.3}, downbeat F {:.3}",
            totals[0] / f64::from(count),
            totals[1] / f64::from(count),
            totals[0] / totals[1],
            totals[2] / f64::from(count),
            totals[3] / f64::from(count),
        );
    }

    fn tag_bpm(path: &Path) -> Option<f32> {
        use lofty::file::TaggedFileExt;
        use lofty::tag::ItemKey;
        let file = lofty::read_from_path(path).ok()?;
        let tag = file.primary_tag().or_else(|| file.first_tag())?;
        let text = tag
            .get_string(ItemKey::IntegerBpm)
            .or_else(|| tag.get_string(ItemKey::Bpm))?;
        text.trim().parse::<f32>().ok()
    }

    fn decode(path: &Path) -> (Vec<f32>, u32) {
        let mut decoder = Decoder::open(path).expect("open");
        let rate = decoder.info().sample_rate_hz;
        let mut mono = Vec::new();
        while let Some(block) = decoder.next_block().expect("block") {
            let ch = block.channels.max(1);
            for frame in block.samples.chunks_exact(ch) {
                mono.push(frame.iter().sum::<f32>() / ch as f32);
            }
        }
        (mono, rate)
    }

    /// F-measure of `test` against `reference` with a 70 ms window, and the
    /// mean absolute offset of matched events in ms.
    fn f_measure(reference: &[f32], test: &[f32]) -> (f64, f64) {
        let mut used = vec![false; test.len()];
        let (mut hits, mut offset) = (0_usize, 0.0_f64);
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
                offset += f64::from(d) * 1000.0;
            }
        }
        let precision = hits as f64 / test.len().max(1) as f64;
        let recall = hits as f64 / reference.len().max(1) as f64;
        let f = if precision + recall > 0.0 {
            2.0 * precision * recall / (precision + recall)
        } else {
            0.0
        };
        (f, offset / hits.max(1) as f64)
    }
}
