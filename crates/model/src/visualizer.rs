//! Shared types for native playback, real-time visualization, and beat/structure analysis.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Number of log-spaced spectrum bins in each [`VisualizerFrame`].
pub const SPECTRUM_BINS: usize = 128;
/// Number of time-domain waveform samples in each [`VisualizerFrame`].
pub const WAVEFORM_SAMPLES: usize = 128;
/// Frequency bands the audio is split into (sub-bass, bass, mids, highs).
pub const DECON_BANDS: usize = 4;
/// Dominant Fourier sine partials reported per [`VisualizerFrame`], one per frequency zone.
pub const PARTIALS: usize = 5;
/// Loudness reported for silence, pauses, and before the meter has 400 ms of audio.
pub const SILENT_LUFS: f32 = -70.0;

/// Real-time audio analysis frame produced by `overtone-audio` and consumed
/// in-process by `overtone-visualizer`.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualizerFrame {
    pub playing: bool,
    pub position: f32,
    pub duration: f32,
    pub sub_bass: f32,
    pub bass: f32,
    pub mids: f32,
    pub highs: f32,
    /// Strongest attack of each drum since the last frame, 0 to 1 against
    /// that voice's own recent peak.
    pub kick_hit: f32,
    pub snare_hit: f32,
    pub hat_hit: f32,
    pub momentary_lufs: f32,
    /// Short-term (3 s) loudness in LUFS, with the same floor.
    pub short_term_lufs: f32,
    /// Smoothed level of the left and right channels, 0 to 1.
    pub rms: [f32; 2],
    /// Peak of the left and right channels, 0 to 1.
    pub peak: [f32; 2],
    /// Stereo correlation: 1 is mono, 0 wide, and -1 out of phase.
    pub correlation: f32,
    /// Smoothed spectral flux: how much new sound just arrived.
    pub onset_flux: f32,
    /// Spectral centroid, smoothed: how bright the sound is.
    pub centroid: f32,
    /// Low-end and treble attack estimates of the mix, which `kick_hit` and
    /// `hat_hit` refine per voice.
    pub kick: f32,
    pub hi_hat: f32,
    /// The playback reached the end of the track.
    pub ended: bool,
    /// The lowest strong partial: cycles in the 1,024-sample window, then
    /// amplitude.
    pub bass_partial: [f32; 2],
    /// The strongest sine in each of five frequency zones, lowest zone first
    /// (25 to 120, 120 to 280, 280 to 650, 650 to 1,500, and 1,500 to
    /// 3,400 Hz): cycles, amplitude, and phase in radians of each.
    pub partials: [[f32; 3]; PARTIALS],
    /// Level of each band from low to high, 0 to 1.
    pub spectrum: [f32; SPECTRUM_BINS],
    /// The latest stretch of the signal, about -1 to 1.
    pub waveform: [f32; WAVEFORM_SAMPLES],
    /// The same stretch split into `DECON_BANDS` bands that add up to it.
    pub band_waves: [[f32; WAVEFORM_SAMPLES]; DECON_BANDS],
}

impl Default for VisualizerFrame {
    fn default() -> Self {
        Self {
            playing: false,
            position: 0.0,
            duration: 0.0,
            sub_bass: 0.0,
            bass: 0.0,
            mids: 0.0,
            highs: 0.0,
            kick_hit: 0.0,
            snare_hit: 0.0,
            hat_hit: 0.0,
            momentary_lufs: SILENT_LUFS,
            short_term_lufs: SILENT_LUFS,
            rms: [0.0; 2],
            peak: [0.0; 2],
            correlation: 1.0,
            onset_flux: 0.0,
            centroid: 0.0,
            kick: 0.0,
            hi_hat: 0.0,
            ended: false,
            bass_partial: [0.0; 2],
            partials: [[0.0; 3]; PARTIALS],
            spectrum: [0.0; SPECTRUM_BINS],
            waveform: [0.0; WAVEFORM_SAMPLES],
            band_waves: [[0.0; WAVEFORM_SAMPLES]; DECON_BANDS],
        }
    }
}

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
