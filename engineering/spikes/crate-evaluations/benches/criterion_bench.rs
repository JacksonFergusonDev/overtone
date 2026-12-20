//! The same benchmarks as `divan_bench.rs`, under criterion 0.8.

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use crate_evaluations_spike::audio_fixture;
use overtone_audio::analysis::{AnalysisOptions, analyze};
use overtone_audio::hash::audio_hash;
use overtone_audio::tags::read_metadata;
use overtone_sync_serato::codec::CrateFile;
use overtone_testkit::Fixture;
use tempfile::TempDir;

fn benches(c: &mut Criterion) {
    let dir = TempDir::new().expect("dir");
    let wav = audio_fixture(dir.path(), "a.wav", 60.0, Fixture::Wav { bits: 16 });
    let flac = audio_fixture(dir.path(), "a.flac", 30.0, Fixture::Flac { bits: 16 });

    c.bench_function("audio_hash_wav_60s", |b| {
        b.iter(|| audio_hash(black_box(&wav)).expect("hash"));
    });
    let options = AnalysisOptions {
        skip_loudness: true,
        ..AnalysisOptions::default()
    };
    let mut slow = c.benchmark_group("slow");
    slow.sample_size(10);
    slow.bench_function("analyze_flac_30s", |b| {
        b.iter(|| analyze(black_box(&flac), &options).expect("analyze"));
    });
    slow.finish();
    c.bench_function("read_metadata_flac", |b| {
        b.iter(|| read_metadata(black_box(&flac)).expect("read"));
    });
    let mut group = c.benchmark_group("serato_crate_parse");
    for tracks in [100_usize, 2000] {
        let mut file = CrateFile::new();
        let paths: Vec<String> = (0..tracks)
            .map(|i| format!("Users/dj/Music/Bass/track number {i:05}.flac"))
            .collect();
        file.set_track_paths(&paths);
        let bytes = file.to_bytes().expect("bytes");
        group.bench_with_input(BenchmarkId::from_parameter(tracks), &bytes, |b, bytes| {
            b.iter(|| CrateFile::parse(black_box(bytes)).expect("parse"));
        });
    }
    group.finish();
}

criterion_group!(group, benches);
criterion_main!(group);
