//! Shared fixtures for the benchmark and property-test spikes.

use std::path::{Path, PathBuf};

use overtone_testkit::{Fixture, Signal, write_fixture};

/// A deterministic stereo 44.1 kHz fixture of `seconds`, noise-like so FLAC
/// can't compress it to nothing.
pub fn audio_fixture(dir: &Path, name: &str, seconds: f32, fixture: Fixture) -> PathBuf {
    let signal = Signal {
        seconds,
        ..Signal::noise(20_000.0)
    };
    let path = dir.join(name);
    write_fixture(&path, &signal, fixture).expect("write fixture");
    path
}
