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

/// Why a track's Beat This! and Music Understanding results disagree enough
/// that a person should check the beat grid. Overtone keeps the Beat This!
/// grid on flagged tracks and never overrides it silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum GridReview {
    /// The tempos differ by something other than a factor of 2.
    TempoDisagrees,
    /// Music Understanding is at double Beat This!'s tempo.
    OctaveDisagrees,
    /// Same tempo, but too few beats fall on each other.
    BeatsDisagree,
    /// Music Understanding's beat intervals vary, so a constant grid and
    /// its global tempo are suspect.
    TempoVaries,
}

impl GridReview {
    /// The name stored in the library.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TempoDisagrees => "tempo_disagrees",
            Self::OctaveDisagrees => "octave_disagrees",
            Self::BeatsDisagree => "beats_disagree",
            Self::TempoVaries => "tempo_varies",
        }
    }

    /// The reason for a person to read.
    pub const fn describe(self) -> &'static str {
        match self {
            Self::TempoDisagrees => {
                "Beat This! and Music Understanding found different tempos. Check the beat grid by ear."
            }
            Self::OctaveDisagrees => {
                "Music Understanding counts twice as fast as Beat This!. Check the tempo octave."
            }
            Self::BeatsDisagree => {
                "Beat This! and Music Understanding place beats in different spots. Check the beat grid by ear."
            }
            Self::TempoVaries => {
                "The tempo varies, so one beat grid may drift. Check the grid by ear."
            }
        }
    }

    /// Reads a stored name.
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::TempoDisagrees,
            Self::OctaveDisagrees,
            Self::BeatsDisagree,
            Self::TempoVaries,
        ]
        .into_iter()
        .find(|review| review.as_str() == text)
    }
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
    ///
    /// A grid fused from both analyses names both, as
    /// `"beat_this_small_coreml+apple_music_understanding"`.
    pub model_used: String,
    /// Set when Beat This! and Music Understanding both ran and disagree,
    /// so the grid (Beat This!'s) needs a person's check.
    #[serde(default)]
    pub grid_review: Option<GridReview>,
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
