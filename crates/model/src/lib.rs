//! Shared domain types for Overtone.
//!
//! These types cross every boundary in the workspace: the SQLite library
//! stores them, audio analysis produces them, sync crates consume them, and
//! the desktop app and CLI serialize them. Keep this crate free of heavy
//! dependencies so every other crate can depend on it.

#[macro_use]
mod known;

mod block;
mod companion;
mod conversion;
mod deck;
mod dj_set;
mod double;
mod error_code;
mod identify;
mod import_check;
mod integrity;
mod key;
mod key_bpm;
mod metadata;
mod moves;
mod music_map;
mod playback;
mod quality;
mod secret;
mod structure;
mod track;
mod vibe;
mod visualizer;

pub use block::{
    Block, BlockId, BlockNameError, BlockTrack, MixPoint, SavedTransition, SetPlan, SetPlanId,
    TransitionId, TransitionSettings, block_name,
};
pub use companion::{CompanionOpKind, DeviceId, HostId, OpId, RemoteTrackId, RemoteVibeId};
pub use conversion::{Conversion, ConversionStatus};
pub use deck::{
    ChannelPose, DeckControl, DeckControlId, DeckLayout, DeckLayoutItem, DeckPose, LayoutRect,
};
pub use dj_set::{SetAnalysis, SetChapter, SetStereo};
pub use double::{
    DeckSide, DoubleAnchor, DoubleAnchorKind, DoubleCompatibility, DoubleDeckSummary,
    DoubleLiveControls, DoublePlan, DoublePlaybackState, DoublePrepareRequest,
    DoubleSessionSnapshot, DoubleStretchMode, DoubleTransitionConfig, DoubleTransitionPreset,
    EQ_KNOB_TRAVEL_DEG, EchoDivision, TransitionAnchor, TransitionCurve, eq_angle_from_gain,
    eq_gain_from_angle,
};
pub use error_code::ErrorCode;
pub use identify::{IdentifiedSong, IdentifyProvider};
pub use import_check::{ImportCheck, ImportFinding, ImportIssue, ImportSeverity};
pub use integrity::IntegrityCheck;
pub use key::MusicalKey;
pub use key_bpm::{BPM_TOLERANCE, EmbeddedKeyBpm, KeyBpm, KeyBpmReading, KeyBpmSource, KeyDisplay};
pub use known::{MaybeKnown, Named};
pub use metadata::{
    FieldSource, FieldValue, MetadataField, MetadataSuggestion, NewSuggestion, Provider,
    SuggestionId, SuggestionStatus,
};
pub use moves::{Comparison, DeckMove, DeckMoveKind, HeldControl, SkippedMove};
pub use music_map::{
    INSTRUMENTAL_MAX_VOCAL, Instrument, InstrumentLane, LOUDNESS_FLOOR_LUFS, MusicMap,
    MusicSummary, STEADY_TEMPO_SPREAD, TimeRange, activity_byte, activity_level, loudness_byte,
    loudness_lufs,
};
pub use playback::{OutputDevice, OutputDevices, PlaybackState};
pub use quality::{
    ForensicFrameGrid, ForensicOpusEdge, ForensicWall, LossyCodec, LoudnessReport, ModelOpinion,
    ModelWindowScore, QualityReport, QualityVerdict, ReviewStatus, SourceCodec, TrackForensics,
    WallShape,
};
pub use secret::Secret;
pub use structure::{BeatStructure, GridReview, SectionKind, TrackSection};
pub use track::{
    AUDIO_EXTENSIONS, AudioFormat, AudioProperties, Track, TrackId, TrackTags, is_audio_extension,
};
pub use vibe::{MAX_VIBE_PATH_CHARS, VIBE_SEPARATOR, Vibe, VibeId, VibePath, VibePathError};
pub use visualizer::{
    DECON_BANDS, PARTIALS, SILENT_LUFS, SPECTRUM_BINS, VisualizerFrame, WAVEFORM_SAMPLES,
};

use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Milliseconds since the Unix epoch, UTC.
pub type UnixMillis = i64;

/// `time` in milliseconds since the Unix epoch, negative for earlier times.
/// Files can be dated before 1970, so everything that stores or compares a
/// modification time has to agree on what those become.
pub fn unix_millis(time: SystemTime) -> UnixMillis {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// The current time, or 0 when the clock is set before 1970.
pub fn now_millis() -> UnixMillis {
    unix_millis(SystemTime::now()).max(0)
}

/// DJ applications Overtone syncs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DjApp {
    Serato,
    Rekordbox,
    Traktor,
}

impl DjApp {
    pub const ALL: [Self; 3] = [Self::Serato, Self::Rekordbox, Self::Traktor];

    /// The name stored in the library.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Serato => "serato",
            Self::Rekordbox => "rekordbox",
            Self::Traktor => "traktor",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|app| app.as_str() == value)
    }

    /// Human-readable product name.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Serato => "Serato DJ",
            Self::Rekordbox => "Rekordbox",
            Self::Traktor => "Traktor Pro",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dj_app_names_never_change() {
        assert_eq!(
            DjApp::ALL.map(DjApp::as_str),
            ["serato", "rekordbox", "traktor"]
        );
        for app in DjApp::ALL {
            assert_eq!(DjApp::parse(app.as_str()), Some(app));
            let json = serde_json::to_string(&app).expect("json");
            assert_eq!(json, format!("\"{}\"", app.as_str()));
        }
        assert_eq!(DjApp::parse("Serato"), None);
    }
}
