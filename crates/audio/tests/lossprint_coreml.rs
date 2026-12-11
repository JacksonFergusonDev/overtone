//! The Core ML backend against tract, lossprint's exact reference, on
//! synthetic files. `examples/lossprint_backends.rs` runs the same
//! comparison on a real library.
#![cfg(target_os = "macos")]

use overtone_audio::analysis::second_opinion::{self, Backend};
use overtone_testkit::{Fixture, Signal, SignalKind, write_fixture};

fn fixture(dir: &std::path::Path, name: &str, signal: Signal) -> std::path::PathBuf {
    let path = dir.join(name);
    write_fixture(&path, &signal, Fixture::Flac { bits: 16 }).expect("write fixture");
    path
}

#[test]
fn coreml_matches_tract() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let long = |sample_rate, channels, cutoff_hz| Signal {
        sample_rate,
        channels,
        seconds: 20.0,
        kind: SignalKind::Noise,
        ..Signal::cd(cutoff_hz)
    };
    let cases = [
        ("cd-full.flac", long(44_100, 2, 21_000.0)),
        ("cd-16k.flac", long(44_100, 2, 16_000.0)),
        ("cd-mono.flac", long(44_100, 1, 19_000.0)),
        ("dat-16k.flac", long(48_000, 2, 16_000.0)),
    ];
    for (name, signal) in cases {
        let path = fixture(dir.path(), name, signal);
        let tract = second_opinion::score_with(&path, Backend::Tract).expect("tract scores");
        let coreml = second_opinion::score_with(&path, Backend::CoreMl).expect("Core ML scores");
        let diff = (tract.transcode_probability - coreml.transcode_probability).abs();
        assert!(
            diff < 0.02,
            "{name}: tract {} against Core ML {}",
            tract.transcode_probability,
            coreml.transcode_probability
        );
        if let (Some(a), Some(b)) = (tract.bitrate_kbps, coreml.bitrate_kbps) {
            assert!(
                (b / a - 1.0).abs() < 0.02,
                "{name}: {a} kbps against {b} kbps"
            );
        }
    }
}

#[test]
fn short_tracks_fall_back_to_tract() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let path = fixture(
        dir.path(),
        "short.flac",
        Signal {
            seconds: 10.0,
            kind: SignalKind::Noise,
            ..Signal::cd(16_000.0)
        },
    );
    // A 10 s window has fewer frames than either Core ML model takes.
    assert!(second_opinion::score_with(&path, Backend::CoreMl).is_none());
    let tract = second_opinion::score_with(&path, Backend::Tract).expect("tract scores");
    let auto = second_opinion::score(&path).expect("audits score it");
    assert_eq!(auto.transcode_probability, tract.transcode_probability);
}
