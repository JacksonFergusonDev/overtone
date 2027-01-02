//! Shared types for Quick Double drop-synced transition auditioning.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{GridReview, SkippedMove, TimeRange, TrackId, TrackSection};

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

/// High-level DJ transition preset for Quick Double.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DoubleTransitionPreset {
    /// Smooth 16-bar pre-drop equal-power blend with gradual low handoff and subtle reverb glue.
    BreakdownBlend,
    /// 4-bar Deck B tease with light HPF tension on Deck A, then a crisp 30 ms cut to Deck B on Drop 0.
    DropSwitchup,
    /// 8-bar pre-drop blend into a full layered double drop where `bass_owner` owns Low.
    #[default]
    DoubleDrop,
    /// 16-bar S-curve blend straddling Drop 0 (`-8b` to `+8b`) with LPF entry and drop bass handoff.
    ExtendedPhrase,
    /// 8-bar exponential HPF sweep out on Deck A + LPF sweep in on Deck B into Drop 0.
    FilterSweep,
    /// 4-bar dotted 3/4 beat-synced stereo echo + plate reverb wash on Deck A that rings over Deck B's drop.
    EchoOutWash,
    /// EQ-only blend: Deck B fades in with its Low off and Mid/High turned down, the EQ
    /// positions swap between the decks, then Deck A fades out.
    EqBlend,
    /// Deck A's platter is thrown backwards and slows with friction; Deck B lands as it ends.
    Backspin,
    /// Deck A's platter brakes to a stop, its pitch falling; Deck B lands as it stops.
    Brake,
    /// A beat-synced echo alone: Deck A's send rises, its fader cuts, and the repeats ring
    /// over Deck B.
    EchoOut,
    /// Reverb alone: Deck A loses its lows and dissolves into a long tail that Deck B comes
    /// in over.
    ReverbOut,
    /// Deck A repeats one beat in a loop that halves to 1/8 beat, then Deck B lands.
    LoopRoll,
}

impl DoubleTransitionPreset {
    pub const ALL: [Self; 12] = [
        Self::BreakdownBlend,
        Self::DropSwitchup,
        Self::DoubleDrop,
        Self::ExtendedPhrase,
        Self::FilterSweep,
        Self::EchoOutWash,
        Self::EqBlend,
        Self::Backspin,
        Self::Brake,
        Self::EchoOut,
        Self::ReverbOut,
        Self::LoopRoll,
    ];
}

/// Degrees an EQ knob travels each side of noon.
pub const EQ_KNOB_TRAVEL_DEG: f32 = 150.0;

/// Linear band gain for an EQ knob at `angle_deg` from noon (negative is left).
///
/// `(1 + angle / 150)^2`, so fully left is `0.0` and noon is `1.0`. Quick Double never
/// boosts: angles right of noon give `1.0`.
pub fn eq_gain_from_angle(angle_deg: f32) -> f32 {
    let travel = 1.0 + angle_deg.clamp(-EQ_KNOB_TRAVEL_DEG, 0.0) / EQ_KNOB_TRAVEL_DEG;
    travel * travel
}

/// Knob angle in degrees from noon for a linear band gain: the inverse of
/// [`eq_gain_from_angle`]. Gains outside `0.0..=1.0` are clamped.
pub fn eq_angle_from_gain(gain: f32) -> f32 {
    (gain.clamp(0.0, 1.0).sqrt() - 1.0) * EQ_KNOB_TRAVEL_DEG
}

/// How the transition window is anchored relative to `Drop 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum TransitionAnchor {
    /// Window `[-duration, 0]`: transition completes on the Drop 0 downbeat.
    #[default]
    PreDrop,
    /// Window `[-duration/2, +duration/2]`: Deck B enters pre-drop, bass swaps at Drop 0, Deck A rides out post-drop.
    StraddleDrop,
    /// Window `[0, +duration]`: both tracks hit Drop 0 together, then Deck A blends out over `duration` bars.
    PostDrop,
}

/// Automation curve shape for fader and filter sweeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum TransitionCurve {
    Linear,
    #[default]
    EqualPower,
    SCurve,
    Exponential,
    StepCut,
}

/// Beat-synced delay division relative to a 4-beat bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum EchoDivision {
    /// 1/4 beat (sixteenth note = `bar / 16`).
    Quarter,
    /// 3/8 beat (dotted eighth = `3 * bar / 32`).
    DottedEighth,
    /// 1/2 beat (eighth note = `bar / 8`).
    Half,
    /// 3/4 beat (dotted quarter = `3 * bar / 16`, classic DJM echo-out).
    #[default]
    ThreeQuarter,
    /// 1 full bar (`bar`).
    OneBar,
}

impl EchoDivision {
    /// Fraction of one 4-beat bar corresponding to this delay division.
    pub const fn bar_fraction(self) -> f64 {
        match self {
            Self::Quarter => 1.0 / 16.0,
            Self::DottedEighth => 3.0 / 32.0,
            Self::Half => 1.0 / 8.0,
            Self::ThreeQuarter => 3.0 / 16.0,
            Self::OneBar => 1.0,
        }
    }
}

/// Composable, zero-allocation transition configuration evaluated over the Quick Double timeline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoubleTransitionConfig {
    pub preset: DoubleTransitionPreset,
    pub anchor: TransitionAnchor,
    /// Transition length in bars (`0.0` = instant 30 ms cut, `0.25` = 1 beat, `4.0`, `8.0`, `16.0`, `32.0`).
    pub duration_bars: f32,
    pub curve: TransitionCurve,
    /// Filter sweep intensity (`0.0..=1.0`, scales preset HPF/LPF depth).
    pub filter_sweep: f32,
    /// Filter resonance (`0.0..=1.0`, maps to Q in `[0.707, 4.5]`).
    pub filter_resonance: f32,
    /// Beat-synced echo division.
    pub echo_division: EchoDivision,
    /// Echo send peak intensity (`0.0..=1.0`).
    pub echo_wet: f32,
    /// Echo feedback (`0.0..=0.85`).
    pub echo_feedback: f32,
    /// Reverb send peak intensity (`0.0..=1.0`).
    pub reverb_wet: f32,
    /// Reverb decay (`0.2..=0.92`).
    pub reverb_decay: f32,
    /// Automatically duck the opposing instrumental deck's Mids by -3.5 dB when only one deck has active vocals.
    pub vocal_ducking: bool,
    /// Bars the EQ swap of [`DoubleTransitionPreset::EqBlend`] takes (`0.0` = instant 30 ms
    /// ramp, `4.0`, `8.0`, `16.0`). Other presets ignore it. Transitions saved before this
    /// field existed load as `0.0`.
    #[serde(default)]
    pub eq_swap_bars: f32,
}

impl DoubleTransitionConfig {
    /// Returns the default transition configuration for a given DJ preset.
    pub const fn for_preset(preset: DoubleTransitionPreset) -> Self {
        match preset {
            DoubleTransitionPreset::BreakdownBlend => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 16.0,
                curve: TransitionCurve::EqualPower,
                filter_sweep: 0.35,
                filter_resonance: 0.15,
                echo_division: EchoDivision::Half,
                echo_wet: 0.0,
                echo_feedback: 0.4,
                reverb_wet: 0.18,
                reverb_decay: 0.55,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::DropSwitchup => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 4.0,
                curve: TransitionCurve::StepCut,
                filter_sweep: 0.25,
                filter_resonance: 0.25,
                echo_division: EchoDivision::Half,
                echo_wet: 0.18,
                echo_feedback: 0.42,
                reverb_wet: 0.0,
                reverb_decay: 0.45,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::DoubleDrop => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 8.0,
                curve: TransitionCurve::Linear,
                filter_sweep: 0.0,
                filter_resonance: 0.0,
                echo_division: EchoDivision::ThreeQuarter,
                echo_wet: 0.0,
                echo_feedback: 0.45,
                reverb_wet: 0.0,
                reverb_decay: 0.5,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::ExtendedPhrase => Self {
                preset,
                anchor: TransitionAnchor::StraddleDrop,
                duration_bars: 16.0,
                curve: TransitionCurve::SCurve,
                filter_sweep: 0.45,
                filter_resonance: 0.2,
                echo_division: EchoDivision::Half,
                echo_wet: 0.0,
                echo_feedback: 0.4,
                reverb_wet: 0.0,
                reverb_decay: 0.5,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::FilterSweep => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 8.0,
                curve: TransitionCurve::Exponential,
                filter_sweep: 0.78,
                filter_resonance: 0.42,
                echo_division: EchoDivision::ThreeQuarter,
                echo_wet: 0.0,
                echo_feedback: 0.45,
                reverb_wet: 0.0,
                reverb_decay: 0.5,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::EchoOutWash => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 4.0,
                curve: TransitionCurve::Exponential,
                filter_sweep: 0.3,
                filter_resonance: 0.2,
                echo_division: EchoDivision::ThreeQuarter,
                echo_wet: 0.65,
                echo_feedback: 0.58,
                reverb_wet: 0.48,
                reverb_decay: 0.72,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::EqBlend => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 8.0,
                curve: TransitionCurve::Linear,
                filter_sweep: 0.0,
                filter_resonance: 0.0,
                echo_division: EchoDivision::Half,
                echo_wet: 0.0,
                echo_feedback: 0.4,
                reverb_wet: 0.0,
                reverb_decay: 0.5,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::Backspin => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 0.5,
                curve: TransitionCurve::Linear,
                filter_sweep: 0.0,
                filter_resonance: 0.0,
                echo_division: EchoDivision::Half,
                echo_wet: 0.0,
                echo_feedback: 0.4,
                reverb_wet: 0.0,
                reverb_decay: 0.5,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::Brake | DoubleTransitionPreset::LoopRoll => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 1.0,
                curve: TransitionCurve::Linear,
                filter_sweep: 0.0,
                filter_resonance: 0.0,
                echo_division: EchoDivision::Half,
                echo_wet: 0.0,
                echo_feedback: 0.4,
                reverb_wet: 0.0,
                reverb_decay: 0.5,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::EchoOut => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 1.0,
                curve: TransitionCurve::Linear,
                filter_sweep: 0.0,
                filter_resonance: 0.0,
                echo_division: EchoDivision::ThreeQuarter,
                echo_wet: 0.9,
                echo_feedback: 0.65,
                reverb_wet: 0.0,
                reverb_decay: 0.5,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
            DoubleTransitionPreset::ReverbOut => Self {
                preset,
                anchor: TransitionAnchor::PreDrop,
                duration_bars: 4.0,
                curve: TransitionCurve::Linear,
                filter_sweep: 0.0,
                filter_resonance: 0.0,
                echo_division: EchoDivision::Half,
                echo_wet: 0.0,
                echo_feedback: 0.4,
                reverb_wet: 0.9,
                reverb_decay: 0.88,
                vocal_ducking: false,
                eq_swap_bars: 0.0,
            },
        }
    }

    /// Returns a clamped copy with every numeric parameter finite and inside safe DSP bounds.
    pub const fn sanitized(mut self) -> Self {
        let defaults = Self::for_preset(self.preset);
        self.duration_bars = clamp_finite(self.duration_bars, 0.0, 32.0, defaults.duration_bars);
        self.filter_sweep = clamp_finite(self.filter_sweep, 0.0, 1.0, defaults.filter_sweep);
        self.filter_resonance =
            clamp_finite(self.filter_resonance, 0.0, 1.0, defaults.filter_resonance);
        self.echo_wet = clamp_finite(self.echo_wet, 0.0, 1.0, defaults.echo_wet);
        self.echo_feedback = clamp_finite(self.echo_feedback, 0.0, 0.85, defaults.echo_feedback);
        self.reverb_wet = clamp_finite(self.reverb_wet, 0.0, 1.0, defaults.reverb_wet);
        self.reverb_decay = clamp_finite(self.reverb_decay, 0.2, 0.92, defaults.reverb_decay);
        self.eq_swap_bars = clamp_finite(self.eq_swap_bars, 0.0, 16.0, defaults.eq_swap_bars);
        self
    }
}

#[inline]
const fn clamp_finite(value: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        fallback
    }
}

impl Default for DoubleTransitionConfig {
    fn default() -> Self {
        Self::for_preset(DoubleTransitionPreset::DoubleDrop)
    }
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
    /// Beat This! couldn't run (for example offline before its model was
    /// downloaded), so beats and sections come from a simple estimator.
    pub beats_estimated: bool,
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
    pub transition: DoubleTransitionConfig,
    pub bass_owner: DeckSide,
    pub stretch_mode: DoubleStretchMode,
}

/// Real-time mixer controls that update atomically without re-decoding or re-stretching.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DoubleLiveControls {
    pub transition: DoubleTransitionConfig,
    pub bass_owner: DeckSide,
    pub solo: Option<DeckSide>,
    pub nudge_ms: f32,
    pub bar_offset_b: i32,
    /// A move to leave out while you listen. Only for listening: nothing
    /// saves it, and loading a pair starts without it.
    #[serde(default)]
    pub without: Option<SkippedMove>,
}

impl DoubleLiveControls {
    /// Returns a copy with transition parameters, `nudge_ms`, and `bar_offset_b` clamped to safe bounds.
    pub const fn sanitized(mut self) -> Self {
        self.transition = self.transition.sanitized();
        self.nudge_ms = clamp_finite(self.nudge_ms, -500.0, 500.0, 0.0);
        self.bar_offset_b = if self.bar_offset_b < -32 {
            -32
        } else if self.bar_offset_b > 32 {
            32
        } else {
            self.bar_offset_b
        };
        self
    }
}

impl Default for DoubleLiveControls {
    fn default() -> Self {
        Self {
            transition: DoubleTransitionConfig::default(),
            bass_owner: DeckSide::A,
            solo: None,
            nudge_ms: 0.0,
            bar_offset_b: 0,
            without: None,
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
    pub transition: DoubleTransitionConfig,
    pub bass_owner: DeckSide,
    pub solo: Option<DeckSide>,
    pub nudge_ms: f32,
    pub bar_offset_b: i32,
    /// The move the engine is leaving out. `None` if it was asked for one the
    /// controls don't make.
    pub without: Option<SkippedMove>,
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
    #[serde(default)]
    pub transition: DoubleTransitionConfig,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_knob_law_maps_angles_to_gains_and_back() {
        assert!((eq_gain_from_angle(0.0) - 1.0).abs() < 1e-6);
        assert!(eq_gain_from_angle(-150.0).abs() < 1e-6);
        assert!((eq_gain_from_angle(-30.0) - 0.64).abs() < 1e-6);
        assert!(eq_gain_from_angle(-999.0).abs() < 1e-6);
        assert!(
            (eq_gain_from_angle(90.0) - 1.0).abs() < 1e-6,
            "never boosts"
        );
        for step in 0..=150_u8 {
            let angle = -f32::from(step);
            let back = eq_angle_from_gain(eq_gain_from_angle(angle));
            assert!((back - angle).abs() < 1e-3, "{angle} came back as {back}");
        }
        assert!(eq_angle_from_gain(2.0).abs() < 1e-6);
        assert!((eq_angle_from_gain(-1.0) + 150.0).abs() < 1e-6);
    }

    #[test]
    fn transitions_saved_before_the_eq_swap_field_still_load() {
        let old = r#"{"preset":"double_drop","anchor":"pre_drop","duration_bars":8.0,
            "curve":"linear","filter_sweep":0.0,"filter_resonance":0.0,
            "echo_division":"three_quarter","echo_wet":0.0,"echo_feedback":0.45,
            "reverb_wet":0.0,"reverb_decay":0.5,"vocal_ducking":false}"#;
        let cfg: DoubleTransitionConfig = serde_json::from_str(old).expect("old JSON");
        assert_eq!(cfg, DoubleTransitionConfig::default());
    }
}
