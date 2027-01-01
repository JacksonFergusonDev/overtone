//! Human-readable formatting helpers for spectral quality verdict reasons.

use overtone_model::AudioFormat;

use super::Wall;
use super::thresholds::{HARD_STEEPNESS_DB_PER_OCT, SUSPECT_MAX_HZ, SUSPECT_MIN_HZ};

pub(super) fn khz(hz: f32) -> String {
    format!("{:.1} kHz", hz / 1000.0)
}

/// A sample rate in kHz without a trailing ".0".
pub(super) fn khz_exact(rate: u32) -> String {
    format!("{} kHz", f64::from(rate) / 1000.0)
}

pub(super) fn container_name(format: AudioFormat) -> &'static str {
    match format {
        AudioFormat::Flac => "FLAC",
        AudioFormat::Wav => "WAV",
        AudioFormat::Aiff => "AIFF",
        AudioFormat::Alac => "ALAC",
        AudioFormat::Mp3 => "MP3",
        AudioFormat::Aac => "AAC",
        AudioFormat::Opus => "Opus",
        AudioFormat::Vorbis => "Vorbis",
        AudioFormat::Other => "lossless",
    }
}

/// The lossy source audio with this wall probably came from. An encoder's
/// low-pass is the end of a two-step edge's shelf, not the step.
pub(super) fn likely_origin(wall: &Wall) -> &'static str {
    match wall.shelf_end_hz {
        c if c < SUSPECT_MIN_HZ => "a low-bitrate (96 kbps or less) lossy source",
        c if c < SUSPECT_MAX_HZ => "a 128 kbps MP3 source",
        c if c < 18_300.0 => "a 160 kbps lossy source",
        c if c < 19_200.0 => "a 192 kbps lossy source",
        c if c < 19_900.0 => "a 224 to 256 kbps lossy source",
        _ => "a 256 to 320 kbps lossy source",
    }
}

pub(super) fn describe_wall(wall: &Wall) -> String {
    let shape = if wall.steepness_db_per_oct >= HARD_STEEPNESS_DB_PER_OCT {
        "Steep cutoff"
    } else {
        "Soft shelf"
    };
    format!(
        "{shape} at {} (\u{2212}{:.0} dB/oct, {:.0} dB drop)",
        khz(wall.cutoff_hz),
        wall.steepness_db_per_oct,
        wall.drop_db
    )
}
