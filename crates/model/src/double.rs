//! Shared types for Quick Double drop-synced transition auditioning.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{GridReview, TimeRange, TrackId, TrackSection};

/// Which deck in a Quick Double pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DeckSide {
    #[default]
    A,
    B,
}

impl DeckSide {
    /// Returns the opposite deck.
    pub const fn flip(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

/// Automatic 3-band Linkwitz-Riley EQ blend preset for Quick Double.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DoubleEqPreset {
    /// Layered double drop: Deck B fades Mids/Highs in over 8 bars of pre-roll with Low killed;
    /// at the drop one deck owns 100% Low while the other gets 0% Low and -2.5 dB Mid.
    #[default]
    BassSwap,
    /// Like [`Self::BassSwap`], plus smoothed (-3.5 dB) Mid ducking on the non-vocal deck
    /// whenever only one deck has active vocals in its `MusicMap`.
    VocalAware,
    /// Sequential transition test: Deck A plays full-range through the buildup and cuts/fades out
    /// on the drop downbeat as Deck B takes over full-range.
    DropSwap,
}

/// How Deck B's tempo is matched to Deck A's tempo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DoubleStretchMode {
    /// Pitch-preserving time-stretch (`signalsmith-stretch`).
    #[default]
    MasterTempo,
    /// Varispeed resampling (`rubato`), shifting pitch with tempo like a turntable without keylock.
    Repitch,
}

/// Where a deck's drop or jump anchor came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DoubleAnchorKind {
    /// Detected `SectionKind::Drop` snapped to its nearest downbeat.
    Drop,
    /// Non-drop structural section fallback when no drop was detected.
    Section,
    /// Hot cue read on demand from `Serato Markers2` or legacy `Serato Markers_`.
    SeratoCue,
    /// First downbeat or fallback grid anchor.
    Downbeat,
}

/// A selectable drop or hot-cue anchor on one deck.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoubleAnchor {
    pub id: String,
    pub label: String,
    pub kind: DoubleAnchorKind,
    /// Raw timestamp in original track seconds.
    pub position_sec: f32,
    /// Timestamp snapped to the nearest downbeat (used for bar-locked alignment).
    pub snapped_sec: f32,
    /// Optional `#rrggbb` cue color from Serato.
    pub color: Option<String>,
}

/// Technical compatibility summary for a Track A + Track B pairing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoubleCompatibility {
    pub bpm_a: Option<f32>,
    pub bpm_b: Option<f32>,
    /// Track B's BPM folded into Track A's octave (`1.0x`, `2.0x`, or `0.5x`).
    pub folded_bpm_b: Option<f32>,
    /// Octave multiplier applied to Track B's nominal BPM (`1.0`, `2.0`, or `0.5`).
    pub octave_factor: f32,
    /// Percentage tempo change applied to Track B to match Track A (`+3.2` means `+3.2%`).
    pub stretch_pct: f32,
    /// Set when `|stretch_pct| > 6.0`, where stretching becomes noticeable.
    pub stretch_warning: bool,
    /// `Some(true)` for same key or Camelot-adjacent (`±1` or relative major/minor);
    /// `None` when either track lacks a parsed key.
    pub harmonic: Option<bool>,
    pub same_key: bool,
    pub camelot_a: Option<String>,
    pub camelot_b: Option<String>,
    /// Whole bars inside the audition window where both tracks have active vocals (`> 0.30`).
    pub vocal_clash_bars: u32,
    /// Intervals on the shared Quick Double timeline (in seconds) where both tracks have vocals.
    pub vocal_clash_spans: Vec<TimeRange>,
    pub grid_review_a: Option<GridReview>,
    pub grid_review_b: Option<GridReview>,
    pub variable_tempo_a: bool,
    pub variable_tempo_b: bool,
    /// Composite technical match score (`0..=100`) used for sorting candidate Track Bs.
    pub score: i32,
}

/// Resolved window, anchors, and level trim for one deck in Quick Double.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoubleDeckSummary {
    pub track_id: TrackId,
    pub bpm: f32,
    pub duration_sec: f32,
    pub anchors: Vec<DoubleAnchor>,
    pub selected_anchor_id: String,
    /// Active drop anchor in original track seconds.
    pub anchor_sec: f32,
    /// Original track timestamp at timeline `0.0` (may be negative if leading silence was padded).
    pub window_start_sec: f32,
    /// Original track timestamp at the end of the decoded window.
    pub window_end_sec: f32,
    /// Duration of one 4-beat bar in original track seconds (before stretching).
    pub bar_sec: f32,
    /// Measured or mapped drop loudness in LUFS.
    pub drop_lufs: f32,
    /// Gain trim in dB applied before the isolator to level the drop toward `-12.0 LUFS`.
    pub trim_db: f32,
    pub has_music_map: bool,
    pub sections: Vec<TrackSection>,
}

/// Complete alignment, EQ, and loudness plan for a loaded Quick Double pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoublePlan {
    pub deck_a: DoubleDeckSummary,
    pub deck_b: DoubleDeckSummary,
    pub compatibility: DoubleCompatibility,
    pub pre_roll_bars: u32,
    pub post_drop_bars: u32,
    /// Duration of one bar on the shared playback timeline (at Deck A's tempo).
    pub bar_duration_sec: f32,
    /// Shared timeline timestamp where both drops hit (`pre_roll_bars * bar_duration_sec`).
    pub drop_timeline_sec: f32,
    /// Total duration of the audition window on the shared playback timeline.
    pub timeline_duration_sec: f32,
    /// Residual kick-transient alignment offset in ms found by `±35 ms` `< 150 Hz` cross-correlation.
    pub auto_micro_offset_ms: f32,
    /// Active micro-offset in ms applied to Deck B (positive delays Deck B; negative advances it).
    pub nudge_ms: f32,
    /// Whole-bar phrase offset applied to Deck B relative to Deck A's drop.
    pub bar_offset_b: i32,
    pub eq_preset: DoubleEqPreset,
    pub bass_owner: DeckSide,
    pub stretch_mode: DoubleStretchMode,
}

/// Real-time mixer controls that update atomically without re-decoding or re-stretching.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoubleLiveControls {
    pub eq_preset: DoubleEqPreset,
    pub bass_owner: DeckSide,
    pub solo: Option<DeckSide>,
    pub nudge_ms: f32,
    pub bar_offset_b: i32,
}

impl Default for DoubleLiveControls {
    fn default() -> Self {
        Self {
            eq_preset: DoubleEqPreset::BassSwap,
            bass_owner: DeckSide::A,
            solo: None,
            nudge_ms: 0.0,
            bar_offset_b: 0,
        }
    }
}

/// Snapshot of the `DoubleDeckMixer` transport and live controls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoublePlaybackState {
    pub active: bool,
    pub playing: bool,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub drop_sec: f64,
    pub ended: bool,
    pub eq_preset: DoubleEqPreset,
    pub bass_owner: DeckSide,
    pub solo: Option<DeckSide>,
    pub nudge_ms: f32,
    pub bar_offset_b: i32,
    pub error: Option<String>,
}

/// Parameters for preparing and loading a Quick Double audition pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoublePrepareRequest {
    pub track_a: TrackId,
    pub track_b: TrackId,
    pub anchor_a_id: Option<String>,
    pub anchor_b_id: Option<String>,
    pub pre_roll_bars: u32,
    pub post_drop_bars: u32,
    pub eq_preset: DoubleEqPreset,
    pub bass_owner: DeckSide,
    pub stretch_mode: DoubleStretchMode,
    pub bar_offset_b: i32,
    /// Explicit manual nudge override in ms; `None` seeds from `auto_micro_offset_ms`.
    pub nudge_ms: Option<f32>,
    pub autoplay: bool,
}

/// Combined response when preparing a Quick Double pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoubleSessionSnapshot {
    pub plan: DoublePlan,
    pub state: DoublePlaybackState,
}
