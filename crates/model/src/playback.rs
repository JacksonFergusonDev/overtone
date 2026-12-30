//! Audio-engine playback transport and output device DTOs.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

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
