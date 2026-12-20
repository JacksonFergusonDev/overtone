//! The spike's benchmarks under divan 0.1. `criterion_bench.rs` measures the same.

use std::path::PathBuf;

use crate_evaluations_spike::audio_fixture;
use divan::Bencher;
use overtone_audio::analysis::{AnalysisOptions, analyze};
use overtone_audio::hash::audio_hash;
use overtone_audio::tags::read_metadata;
use overtone_sync_serato::codec::CrateFile;
use overtone_testkit::Fixture;
use tempfile::TempDir;

fn main() {
    divan::main();
}

fn fixtures() -> (TempDir, PathBuf, PathBuf) {
    let dir = TempDir::new().expect("dir");
    let wav = audio_fixture(dir.path(), "a.wav", 60.0, Fixture::Wav { bits: 16 });
    let flac = audio_fixture(dir.path(), "a.flac", 30.0, Fixture::Flac { bits: 16 });
    (dir, wav, flac)
}

#[divan::bench]
fn audio_hash_wav_60s(bencher: Bencher) {
    let (_dir, wav, _) = fixtures();
    bencher.bench_local(|| audio_hash(divan::black_box(&wav)).expect("hash"));
}

#[divan::bench(sample_count = 10)]
fn analyze_flac_30s(bencher: Bencher) {
    let (_dir, _, flac) = fixtures();
    let options = AnalysisOptions {
        skip_loudness: true,
        ..AnalysisOptions::default()
    };
    bencher.bench_local(|| analyze(divan::black_box(&flac), &options).expect("analyze"));
}

#[divan::bench]
fn read_metadata_flac(bencher: Bencher) {
    let (_dir, _, flac) = fixtures();
    bencher.bench_local(|| read_metadata(divan::black_box(&flac)).expect("read"));
}

#[divan::bench(args = [100, 2000])]
fn serato_crate_parse(bencher: Bencher, tracks: usize) {
    let mut file = CrateFile::new();
    let paths: Vec<String> = (0..tracks)
        .map(|i| format!("Users/dj/Music/Bass/track number {i:05}.flac"))
        .collect();
    file.set_track_paths(&paths);
    let bytes = file.to_bytes().expect("bytes");
    bencher.bench_local(|| CrateFile::parse(divan::black_box(&bytes)).expect("parse"));
}
