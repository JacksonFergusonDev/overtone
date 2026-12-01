//! Shared types for native playback, real-time visualization, and beat/structure analysis.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// High-level structural section of a track, anchored to phrase boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    Intro,
    Verse,
    Buildup,
    Drop,
    Breakdown,
    Outro,
}

/// One structural section detected in a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackSection {
    pub start_sec: f32,
    pub end_sec: f32,
    pub kind: SectionKind,
    /// Relative normalized energy in `0.0..=1.0`.
    pub energy: f32,
}

/// Beat, downbeat, and long-form structural analysis for a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BeatStructure {
    pub bpm: f32,
    /// Beat timestamps in seconds.
    pub beats: Vec<f32>,
    /// Downbeat ("the 1") timestamps in seconds.
    pub downbeats: Vec<f32>,
    /// Phrase boundary timestamps (typically every 8 or 16 bars) in seconds.
    pub phrase_boundaries: Vec<f32>,
    /// Long-form structural sections (intro, buildup, drop, breakdown, outro).
    pub sections: Vec<TrackSection>,
    pub duration_sec: f32,
    /// Which model/engine produced the beat grid (e.g. `"beat_this_small"` or `"dsp_fallback"`).
    pub model_used: String,
}

/// Snapshot of the native Rust audio engine's transport state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlaybackState {
    pub playing: bool,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub volume: f32,
    pub ended: bool,
    pub error: Option<String>,
}

/// An audio output device playback can use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OutputDevice {
    /// Stable across launches and reconnections: cpal's id, the CoreAudio
    /// device UID on macOS.
    pub id: String,
    pub name: String,
}

/// The connected output devices and the one playback is set to use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OutputDevices {
    pub devices: Vec<OutputDevice>,
    /// The system default output, which playback follows unless a device
    /// is chosen.
    pub default_id: Option<String>,
    /// The chosen device, or `None` to follow the system default. It may be
    /// missing from `devices` while it's disconnected, in which case
    /// playback uses the default until it's back.
    pub selected: Option<OutputDevice>,
}
