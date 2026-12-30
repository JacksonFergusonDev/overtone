//! From spectral summaries to a quality verdict.
//!
//! The guiding rule is "protect authentic files first": a verdict only asks
//! the DJ to listen and look, but a false Suspect on a favourite track
//! erodes trust in every other flag. So the detector looks for the specific
//! fingerprint of an encoder low-pass, not for "not much treble":
//!
//! 1. **A wall.** Within about 1.25 kHz the smoothed mean spectrum falls by
//!    at least [`WALL_MIN_DROP_DB`]. Lossy encoders cut with a transition
//!    a few hundred hertz wide; natural roll-off (tape, vinyl, a warm
//!    master, a low-pass in the mix) falls a few dB per 500 Hz.
//! 2. **Nothing comes back.** Above the wall, the mean stays flat (no band
//!    rises more than [`RETURN_MAX_DB`] over the floor) and the 99th
//!    percentile peak-hold stays at least [`HOLD_GAP_MIN_DB`] below the
//!    program just under the wall. Sparse genuine treble (hats every few
//!    bars) fails this test even when the mean looks like a wall.
//! 3. **Steepness.** The local slope across the cutoff, in dB per octave
//!    over a 500 Hz span, separates a hard encoder wall
//!    ([`HARD_STEEPNESS_DB_PER_OCT`]) from a soft shelf.
//! 4. **Context.** The same wall means different things in different
//!    containers: a 16 kHz wall is normal for a 128 kbps MP3, suspicious in
//!    a FLAC or in a "320 kbps" MP3, and a wall at 22 kHz in a 96 kHz file
//!    means the hi-res container holds CD-rate audio.
//!
//! Opus leaves a fingerprint of its own: it codes nothing above 20 kHz, and
//! decoded, that band holds only a flat wash of leakage 17-26 dB under the
//! music. A lossless file with that step ([`OpusEdge`]) is Suspect.
//!
//! Without a wall, the verdict rests on how far content reaches. When it
//! fades out gradually or there is too little treble to see a wall at all,
//! the answer is [`QualityVerdict::Inconclusive`], never Suspect.
//!
//! Lossless files also get a second signal that doesn't depend on the
//! spectrum: the [frame grid](super::frame_grid) a decoded MP3 or AAC
//! leaves behind. A grid makes the file Suspect whatever its spectrum looks
//! like, which catches LAME V0 and 256 kbps AAC sources that keep content
//! to the top of the band. A search that comes back clean doesn't clear a
//! file: it lowers the confidence of the Warning for a steep cutoff at
//! 19.6-20.8 kHz, where 320 kbps transcodes and genuine masters look alike,
//! because an Opus, Vorbis, or resampled source leaves no grid either.
//!
//! All thresholds are in [`thresholds`]. See
//! `engineering/decisions/audio-quality-analysis.md` for the calibration
//! measurements behind them.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "frequency-to-index conversions on bounded, non-negative values"
)]

mod explain;
mod grid;
mod policy;
#[cfg(test)]
mod tests;
mod thresholds;

use super::frame_grid::FrameGridCheck;

#[cfg(doc)]
use overtone_model::QualityVerdict;

#[cfg(test)]
pub(crate) use policy::Judgement;
pub(crate) use policy::{Context, judge};
pub(crate) use thresholds::expected_ceiling;
pub use thresholds::{
    CONTENT_MIN_DB, FLAT_FLOOR_MAX_SPREAD_DB, FLAT_FLOOR_MIN_DROP_DB, FLAT_FLOOR_MIN_SPAN_HZ,
    FLOOR_MAX_SPREAD_DB, GRID_HZ, HARD_STEEPNESS_DB_PER_OCT, HIRES_CONTENT_MIN_HZ,
    HIRES_MIN_RATE_HZ, HIRES_ULTRA_LO_HZ, HIRES_UPSAMPLE_SUSPECT_DROP_DB,
    HIRES_UPSAMPLE_WARNING_DROP_DB, HOLD_GAP_MIN_DB, LAME_EXPECTED_CAP_HZ, LOSSY_SUSPECT_MARGIN_HZ,
    LOSSY_WARNING_MARGIN_HZ, MIN_ACTIVE_SECONDS, MIN_PROGRAM_DB, OPUS_EDGE_HZ,
    OPUS_EDGE_TOLERANCE_HZ, OPUS_FLOOR_MAX_SPREAD_DB, OPUS_FLOOR_MAX_TILT_DB, OPUS_MAX_STEP_DB,
    OPUS_MIN_STEP_DB, OPUS_SHARPNESS, PASS_MIN_HZ, RETURN_MAX_DB, SCAN_MIN_HZ, SHELF_BELOW_DB,
    SHELF_MAX_HZ, SHELF_MIN_HZ, SHELF_OVER_FLOOR_DB, SHELF_PEAK_BELOW_DB, SHELF_STEP_MAX_HZ,
    SMOOTH_HZ, SOFT_STEEPNESS_DB_PER_OCT, SPORADIC_CONTENT_MARGIN_HZ, SPORADIC_OVER_FLOOR_DB,
    STEP_MIN_DB, STEP_SHARPNESS, SUSPECT_MAX_HZ, SUSPECT_MIN_HZ, SUSPECT_STEEP_MAX_HZ,
    VERY_STEEP_DB_PER_OCT, WALL_MIN_DROP_DB, expected_lossy_cutoff_hz,
};

/// How a detected wall looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallKind {
    /// Steep with a flat floor: the shape of an encoder low-pass.
    Hard,
    /// A clear drop, but a shelf rather than a cliff (AAC-style, or an EQ).
    Soft,
}

/// A detected high-frequency wall.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wall {
    pub kind: WallKind,
    pub cutoff_hz: f32,
    /// Where the fall reaches its floor: the end of a faint shelf above a
    /// two-step edge (see [`SHELF_MIN_HZ`]), otherwise the cutoff itself.
    pub shelf_end_hz: f32,
    /// Mean level 250-1000 Hz below the wall minus the level above it.
    pub drop_db: f32,
    /// Local fall across the cutoff over a 500 Hz span, as a positive number.
    pub steepness_db_per_oct: f32,
    /// Standard deviation of the floor above the wall.
    pub floor_spread_db: f32,
    /// Peak-hold gap between program under the wall and anything above it.
    pub hold_gap_db: f32,
    /// Set when some passages still carry content well above the wall
    /// (more than [`SPORADIC_CONTENT_MARGIN_HZ`]), up to this frequency.
    /// A lower-bitrate source can't produce that, so the wall is weaker
    /// evidence: often an encoder dropping its top band in busy passages.
    pub sporadic_content_to_hz: Option<f32>,
}

/// Measurements behind a verdict, kept for calibration and the UI.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectralFeatures {
    /// Median smoothed level in 1-8 kHz, in dB.
    pub reference_db: f32,
    /// Median smoothed level in 11-15 kHz, in dB.
    pub treble_db: f32,
    pub wall: Option<Wall>,
    /// Highest frequency whose peak-hold level reaches [`CONTENT_MIN_DB`].
    pub content_edge_hz: Option<f32>,
    pub active_seconds: f32,
    /// True average bitrate from the compressed packet sizes.
    pub bitrate_kbps: Option<u32>,
    /// Whether a lossy encoder's frame grid shows in the decoded audio.
    pub frame_grid: FrameGridCheck,
    /// The step an Opus encoder leaves at 20 kHz, when the spectrum has it.
    pub opus_edge: Option<OpusEdge>,
    /// Lowpass filter frequency declared in the MP3 LAME header, in Hz.
    pub lame_lowpass_hz: Option<u32>,
}

/// The shape an Opus encoder leaves at the top of the band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpusEdge {
    /// Where the fall crosses halfway, within [`OPUS_EDGE_TOLERANCE_HZ`] of
    /// [`OPUS_EDGE_HZ`].
    pub edge_hz: f32,
    /// Level just under the edge minus the floor above it.
    pub step_db: f32,
    /// Standard deviation of the floor above the edge.
    pub floor_spread_db: f32,
}
