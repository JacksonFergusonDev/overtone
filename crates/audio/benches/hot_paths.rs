//! Benchmarks for the per-file work a scan and an audit repeat: hashing the
//! audio, the spectral analysis, and the tag read.
//!
//! Run them on a quiet machine with `just bench`. Under load, criterion's
//! estimates can be several times too high.

use std::hint::black_box;
use std::path::{Path, PathBuf};

use criterion::{Criterion, criterion_group, criterion_main};
use overtone_audio::analysis::{AnalysisOptions, analyze};
use overtone_audio::hash::audio_hash;
use overtone_audio::tags::read_metadata;
use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

/// Stereo 44.1 kHz noise, so that FLAC can't compress it to nothing.
fn fixture(dir: &Path, name: &str, seconds: f32, format: Fixture) -> PathBuf {
    let signal = Signal {
        seconds,
        ..Signal::noise(20_000.0)
    };
    let path = dir.join(name);
    write_fixture(&path, &signal, format).expect("write fixture");
    path
}

fn hot_paths(c: &mut Criterion) {
    let dir = TempDir::new().expect("temporary folder");
    let wav = fixture(dir.path(), "a.wav", 60.0, Fixture::Wav { bits: 16 });
    let flac = fixture(dir.path(), "a.flac", 30.0, Fixture::Flac { bits: 16 });

    c.bench_function("audio_hash/wav_60s", |b| {
        b.iter(|| audio_hash(black_box(&wav)).expect("hash"));
    });
    c.bench_function("read_metadata/flac_30s", |b| {
        b.iter(|| read_metadata(black_box(&flac)).expect("read"));
    });

    // Decode, spectrum and verdict. Loudness is measured separately.
    let options = AnalysisOptions {
        skip_loudness: true,
        ..AnalysisOptions::default()
    };
    let mut slow = c.benchmark_group("analyze");
    slow.sample_size(10);
    slow.bench_function("flac_30s", |b| {
        b.iter(|| analyze(black_box(&flac), &options).expect("analyze"));
    });
    slow.finish();
}

criterion_group!(benches, hot_paths);
criterion_main!(benches);
