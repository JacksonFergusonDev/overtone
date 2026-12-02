//! Compares Overtone's Rust port of LibKeyFinder with the C++ library on the
//! same decoded mono audio. Usage:
//!   keyport-verify triad
//!   keyport-verify run <music dir> [threads]   (JSONL per track on stdout)
use std::path::Path;
use std::time::Instant;

use overtone_audio::analysis::Decoder;
use overtone_audio::analysis::key::{CHROMA_BANDS, KeyAnalyzer, key_of_chroma, key_scores};
use overtone_model::MusicalKey;
use rayon::prelude::*;

unsafe extern "C" {
    fn kf_key(mono: *const f32, n: usize, sr: u32) -> i32;
    fn kf_chroma(mono: *const f32, n: usize, sr: u32, out: *mut f64) -> i32;
}

fn from_index(i: i32) -> Option<MusicalKey> {
    if !(0..24).contains(&i) {
        return None;
    }
    Some(MusicalKey::new(9 + (i / 2) as u8, i % 2 == 1))
}

fn name(k: Option<MusicalKey>) -> String {
    k.map_or("silence".into(), |k| k.camelot())
}

fn sine(i: usize, hz: f64, rate: u32) -> f32 {
    (2.0 * std::f64::consts::PI * hz * i as f64 / f64::from(rate)).sin() as f32
}

fn triad() {
    let rate = 44_100;
    let samples: Vec<f32> = (0..rate as usize)
        .map(|i| sine(i, 440.0, rate) + sine(i, 523.2511, rate) + sine(i, 659.2551, rate))
        .collect();
    let mut out = [0.0; 72];
    let k = unsafe { kf_chroma(samples.as_ptr(), samples.len(), rate, out.as_mut_ptr()) };
    let mut a = KeyAnalyzer::new(rate).unwrap();
    a.push(&samples);
    let rust = a.chroma();
    println!("cpp key {}", name(from_index(k)));
    for b in 0..72 {
        let rel = (rust[b] - out[b]).abs() / out[b].abs().max(1e-300);
        println!("{b} {:e} {:e} rel {:e}", out[b], rust[b], rel);
    }
}

fn decode(path: &Path) -> Option<(Vec<f32>, u32, KeyAnalyzer, f64)> {
    let mut dec = Decoder::open(path).ok()?;
    let mut rate = dec.info().sample_rate_hz;
    let mut all = Vec::new();
    let mut mono = Vec::new();
    let mut analyzer: Option<KeyAnalyzer> = None;
    let mut rust_secs = 0.0;
    while let Ok(Some(block)) = dec.next_block() {
        if rate == 0 {
            rate = block.sample_rate;
        }
        mono.clear();
        let scale = 1.0 / block.channels as f32;
        for frame in block.samples.chunks_exact(block.channels) {
            let mut sum = 0.0;
            for &s in frame {
                sum += s;
            }
            mono.push(sum * scale);
        }
        all.extend_from_slice(&mono);
        let t = Instant::now();
        analyzer.get_or_insert_with(|| KeyAnalyzer::new(rate).unwrap()).push(&mono);
        rust_secs += t.elapsed().as_secs_f64();
    }
    Some((all, rate, analyzer?, rust_secs))
}

fn run(dir: &str, threads: usize) {
    let files: Vec<_> = walkdir::WalkDir::new(dir)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            ["mp3", "flac", "wav", "aiff", "aif", "m4a"].contains(&ext.as_str())
        })
        .collect();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        files.par_iter().for_each(|path| {
            let t = Instant::now();
            let Some((all, rate, analyzer, mut rust_secs)) = decode(path) else {
                println!("{{\"path\":{:?},\"error\":\"decode\"}}", path.display().to_string());
                return;
            };
            let decode_secs = t.elapsed().as_secs_f64() - rust_secs;
            let t = Instant::now();
            let chroma = analyzer.chroma();
            let rust = key_of_chroma(&chroma);
            rust_secs += t.elapsed().as_secs_f64();
            let t = Instant::now();
            let mut cpp_chroma = [0.0; CHROMA_BANDS];
            let cpp_index = unsafe { kf_chroma(all.as_ptr(), all.len(), rate, cpp_chroma.as_mut_ptr()) };
            let cpp_secs = t.elapsed().as_secs_f64();
            let cpp = from_index(cpp_index);
            let scores = key_scores(&chroma);
            let margin = if scores.len() > 1 { scores[0].1 - scores[1].1 } else { 0.0 };
            let max_rel = chroma
                .iter()
                .zip(&cpp_chroma)
                .map(|(a, b)| (a - b).abs() / b.abs().max(1e-30))
                .fold(0.0_f64, f64::max);
            let cpp_scores = key_scores(&cpp_chroma);
            println!(
                "{{\"path\":{:?},\"rate\":{},\"secs\":{:.1},\"cpp\":\"{}\",\"rust\":\"{}\",\"cpp_check\":\"{}\",\"margin\":{:e},\"chroma_max_rel\":{:e},\"rust_ms\":{:.1},\"cpp_ms\":{:.1},\"decode_ms\":{:.1},\"rust_top2\":\"{} {} / {} {}\",\"cpp_top2\":\"{} {} / {} {}\"}}",
                path.display().to_string(),
                rate,
                all.len() as f64 / f64::from(rate),
                name(cpp),
                name(rust),
                name(key_of_chroma(&cpp_chroma)),
                margin,
                max_rel,
                rust_secs * 1e3,
                cpp_secs * 1e3,
                decode_secs * 1e3,
                scores[0].0.camelot(), scores[0].1, scores[1].0.camelot(), scores[1].1,
                cpp_scores[0].0.camelot(), cpp_scores[0].1, cpp_scores[1].0.camelot(), cpp_scores[1].1,
            );
        });
    });
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("triad") => triad(),
        Some("run") => run(&args[2], args.get(3).and_then(|s| s.parse().ok()).unwrap_or(4)),
        Some("key") => {
            // single file, plain kf_key for sanity
            let (all, rate, analyzer, _) = decode(Path::new(&args[2])).unwrap();
            let k = unsafe { kf_key(all.as_ptr(), all.len(), rate) };
            println!("cpp {} rust {}", name(from_index(k)), name(analyzer.finish()));
        }
        _ => eprintln!("usage: triad | run <dir> [threads] | key <file>"),
    }
}
