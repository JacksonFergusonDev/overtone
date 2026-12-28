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
//! All thresholds are in this file. See
//! `engineering/decisions/audio-quality-analysis.md` for the calibration
//! measurements behind them.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "frequency-to-index conversions on bounded, non-negative values"
)]

use overtone_model::{AudioFormat, QualityVerdict};

use super::frame_grid::{FrameGrid, FrameGridCheck, LossyCodec};
use super::spectrum::{FLOOR_DB, Summary};

// --- Thresholds -------------------------------------------------------------
//
// | Constant                    | Value      | Meaning                                                     |
// |-----------------------------|------------|-------------------------------------------------------------|
// | GRID_HZ                     | 50 Hz      | Resolution of the smoothed spectrum                         |
// | SMOOTH_HZ                   | 150 Hz     | Median filter width (removes tones, keeps a step sharp)     |
// | MIN_ACTIVE_SECONDS          | 2 s        | Less audible audio than this is Inconclusive                |
// | SCAN_MIN_HZ                 | 11 kHz     | Lowest wall considered (bass-heavy material is protected)   |
// | WALL_MIN_DROP_DB            | 20 dB      | Fall between 250-1000 Hz below and above a wall             |
// | FLAT_FLOOR_MIN_DROP_DB      | 12 dB      | ...or this onto a floor flat to within 1 dB over 2 kHz+     |
// | RETURN_MAX_DB               | 10 dB      | Max rise of the mean above the floor past a wall            |
// | HOLD_GAP_MIN_DB             | 20 dB      | Peak-hold gap between program under the wall and above it   |
// | HARD_STEEPNESS_DB_PER_OCT   | 250 dB/oct | Local slope of an encoder wall                              |
// | VERY_STEEP_DB_PER_OCT       | 600 dB/oct | Slope needed to call a 17.2-19.6 kHz wall Suspect           |
// | SOFT_STEEPNESS_DB_PER_OCT   | 80 dB/oct  | Below this a drop is a roll-off, not a wall                 |
// | FLOOR_MAX_SPREAD_DB         | 8 dB       | Std dev of the floor 0.5-1.5 kHz above a hard wall          |
// | SHELF_MIN_HZ..SHELF_MAX_HZ  | 0.4-2.5 k  | Width of a faint shelf between a sharp step and the floor   |
// | SHELF_STEP_MAX_HZ           | 17 kHz     | Highest step treated as a two-step edge (sfb21 boundary)    |
// | SHELF_BELOW_DB              | 12 dB      | A shelf averages at least this far under the music          |
// | SHELF_PEAK_BELOW_DB         | 8 dB       | Nothing on the shelf rises closer than this to the music    |
// | STEP_MIN_DB                 | 12 dB      | Fall across 500 Hz at the top of a shelf: a step, not a fade |
// | STEP_SHARPNESS              | 0.65       | Share of that fall within 200 Hz (a straight fade has 0.4)  |
// | SHELF_OVER_FLOOR_DB         | 6 dB       | A shelf sits at least this far over the floor               |
// | OPUS_EDGE_HZ                | 20 kHz     | Opus's last band edge; nothing is coded above it            |
// | OPUS_MIN/MAX_STEP_DB        | 15.5-40 dB | Step at that edge onto a flat floor of codec leakage        |
// | OPUS_FLOOR_MAX_SPREAD_DB    | 1.2 dB     | Std dev of that floor from 20.25 kHz to the top             |
// | OPUS_FLOOR_MAX_TILT_DB      | 1.25 dB    | Fall from the floor's lower half to its upper half          |
// | SPORADIC_CONTENT_MARGIN_HZ  | 1500 Hz    | Content edge this far above a wall: band isn't empty        |
// | SPORADIC_OVER_FLOOR_DB      | 12 dB      | ...and its peak-hold must clear the floor's mean by this    |
// | MIN_PROGRAM_DB              | -75 dB     | Quieter program can't support a judgement without a wall    |
// | CONTENT_MIN_DB              | -115 dB    | Peak-hold level that counts as content (16-bit floor -131)  |
// | SUSPECT_MIN_HZ..SUSPECT_MAX | 15-17.2 k  | Hard wall in a lossless file: typical 128 kbps origin       |
// | SUSPECT_STEEP_MAX_HZ        | 19.6 kHz   | Upper end of the very-steep Suspect band (160-256 kbps)     |
// | PASS_MIN_HZ                 | 20.8 kHz   | Content or wall at or above this is a full-band CD master   |
// | HIRES_MIN_RATE_HZ           | 88.2 kHz   | Sample rates judged as hi-res                               |
// | HIRES_CONTENT_MIN_HZ        | 24.5 kHz   | Hi-res must carry content above this                        |
// | HIRES_ULTRA_LO_HZ           | 25.5 kHz   | Start of ultrasonic floor check above 48 kHz Nyquist        |
// | HIRES_UPSAMPLE_SUSPECT_DROP | 18 dB      | CD/48k Nyquist drop onto empty/flat floor: Suspect upsample |
// | HIRES_UPSAMPLE_WARNING_DROP | 14 dB      | Smaller Nyquist drop onto empty/flat floor: Warning         |
// | LOSSY_SUSPECT_MARGIN_HZ     | 1500 Hz    | Wall this far under the bitrate's expected cutoff: upscaled |
// | LOSSY_WARNING_MARGIN_HZ     | 700 Hz     | Wall this far under it: Warning                             |
// | LAME_EXPECTED_CAP_HZ        | 19.6 kHz   | Cap when raising expected cutoff from verified LAME lowpass |
// | OPUS_LOSSY_MIN_STEP_DB      | 12 dB      | 20 kHz step onto flat floor in 48 kHz lossy (15.5+ Suspect) |
// | ROLLOFF_REF_DROP_DB         | 28 dB      | Pre-wall rolloff protecting genuinely low-passed lossy      |

/// Resolution of the smoothed spectrum the detector works on.
pub const GRID_HZ: f32 = 50.0;
/// Width of the median filter that builds the smoothed spectrum. A median
/// removes isolated tones (a 15.7 kHz CRT whine on a vinyl rip) that a mean
/// would smear, and keeps a step sharp.
pub const SMOOTH_HZ: f32 = 150.0;
/// Tracks with less audible audio than this are Inconclusive.
pub const MIN_ACTIVE_SECONDS: f32 = 2.0;
/// Walls below this frequency are not considered. Bass-heavy material
/// (dub, ambient, older masters) often carries nothing up here at all.
pub const SCAN_MIN_HZ: f32 = 11_000.0;
/// Minimum fall between the mean levels 250-1000 Hz below and above a wall.
pub const WALL_MIN_DROP_DB: f32 = 20.0;
/// A step onto a flat floor needs only this much drop (and a peak-hold gap
/// 2 dB smaller), when the floor spans [`FLAT_FLOOR_MIN_SPAN_HZ`] with a
/// standard deviation under [`FLAT_FLOOR_MAX_SPREAD_DB`].
pub const FLAT_FLOOR_MIN_DROP_DB: f32 = 12.0;
pub const FLAT_FLOOR_MAX_SPREAD_DB: f32 = 1.0;
pub const FLAT_FLOOR_MIN_SPAN_HZ: f32 = 2000.0;
/// How far the smoothed mean may rise above the floor anywhere past a wall.
pub const RETURN_MAX_DB: f32 = 10.0;
/// Minimum gap between the peak-hold level just under a wall and the
/// loudest peak-hold band above it.
pub const HOLD_GAP_MIN_DB: f32 = 20.0;
/// Local slope across the cutoff that marks a hard encoder wall.
pub const HARD_STEEPNESS_DB_PER_OCT: f32 = 250.0;
/// Slope needed to call a wall between 17.2 and 19.6 kHz Suspect rather
/// than Warning.
pub const VERY_STEEP_DB_PER_OCT: f32 = 600.0;
/// Below this slope a drop is a roll-off, not a wall.
pub const SOFT_STEEPNESS_DB_PER_OCT: f32 = 80.0;
/// Width of the faint shelf in a LAME-style two-step edge: a sharp step at
/// the encoder's sfb21 boundary, sparse content for a few hundred hertz to
/// about two kilohertz, then the floor. The cutoff is the step, not the end
/// of the shelf. Covers the full span over which `find_wall`'s +/-1 kHz drop
/// window can merge the two steps into one cluster.
pub const SHELF_MIN_HZ: f32 = 400.0;
pub const SHELF_MAX_HZ: f32 = 2500.0;
/// The step of a two-step edge sits at or below the MP3 sfb21 boundary,
/// about 16 kHz at 44.1 kHz. Higher up, a "shelf" is the transition band of
/// an encoder's or a master's own low-pass, and its end is the cutoff.
pub const SHELF_STEP_MAX_HZ: f32 = 17_000.0;
/// A shelf averages at least this far under the music just below the step.
pub const SHELF_BELOW_DB: f32 = 12.0;
/// No point on the shelf may rise closer than this to the music below it.
/// Tolerates small ripples in the shelf while rejecting a second band of
/// real treble.
pub const SHELF_PEAK_BELOW_DB: f32 = 8.0;
/// Fall across 500 Hz at the top of a shelf. A gentle fade into a wall
/// falls a few dB here; an encoder step falls 20 or more.
pub const STEP_MIN_DB: f32 = 12.0;
/// Share of that fall that must happen within 200 Hz. Whatever its slope, a
/// straight fade has 0.4 of it there, and up to 0.6 where the fade begins.
/// Encoder steps in real tracks measured 0.69 to 0.86.
pub const STEP_SHARPNESS: f32 = 0.65;
/// A shelf sits at least this far over the floor past the wall.
pub const SHELF_OVER_FLOOR_DB: f32 = 6.0;
/// Opus codes nothing above its last band edge, 20 kHz, whatever the
/// bitrate. Decoded, the band above holds only a flat wash of leakage from
/// the codec's short-overlap windows, 13-30 dB under the music: far louder
/// than the noise floor under a mastering low-pass, and flatter than any
/// genuine treble. The edge must fall within [`OPUS_EDGE_TOLERANCE_HZ`].
pub const OPUS_EDGE_HZ: f32 = 20_000.0;
pub const OPUS_EDGE_TOLERANCE_HZ: f32 = 150.0;
/// Fall from 19.3-19.85 kHz to the floor above the Opus edge. Opus
/// encodes of real music measured 17.2-26.2 dB; a genuine 24-bit master
/// with a gentle 20 kHz roll-off measured 14.1 dB.
pub const OPUS_MIN_STEP_DB: f32 = 15.5;
pub const OPUS_MAX_STEP_DB: f32 = 40.0;
/// Largest standard deviation of the floor from 20.25 kHz to the top.
pub const OPUS_FLOOR_MAX_SPREAD_DB: f32 = 1.2;
/// Largest difference between the floor's lower and upper halves. A gentle
/// mastering low-pass near 20 kHz keeps sloping down; Opus leakage doesn't.
pub const OPUS_FLOOR_MAX_TILT_DB: f32 = 1.25;
/// Share of the step that must happen within 500 Hz of the edge.
pub const OPUS_SHARPNESS: f32 = 0.7;
/// Largest standard deviation of a flat floor above a hard wall.
pub const FLOOR_MAX_SPREAD_DB: f32 = 8.0;
/// Peak-hold level that counts as content. 16-bit dither reads about
/// -131 dB per bin, so this leaves margin above any noise floor.
pub const CONTENT_MIN_DB: f32 = -115.0;
/// Hard walls from here to [`SUSPECT_MAX_HZ`] in a lossless container are
/// Suspect (typical of 128 kbps MP3, whose sfb21 cut sits near 16 kHz).
pub const SUSPECT_MIN_HZ: f32 = 15_000.0;
pub const SUSPECT_MAX_HZ: f32 = 17_200.0;
/// Very steep walls up to here are Suspect; less steep ones are Warning.
pub const SUSPECT_STEEP_MAX_HZ: f32 = 19_600.0;
/// Content (or an anti-alias wall) at or above this is a full-band master.
pub const PASS_MIN_HZ: f32 = 20_800.0;
/// Sample rates at or above this are judged as hi-res.
pub const HIRES_MIN_RATE_HZ: u32 = 88_200;
/// A hi-res file must carry content above this to be more than CD audio.
pub const HIRES_CONTENT_MIN_HZ: f32 = 24_500.0;
/// Start of the ultrasonic band checked above 48 kHz Nyquist and its
/// resampler transition band.
pub const HIRES_ULTRA_LO_HZ: f32 = 25_500.0;
const HIRES_ULTRA_MIN_SPAN_HZ: f32 = 4_000.0;
const HIRES_EMPTY_MEAN_DB: f32 = -120.0;
const HIRES_EMPTY_HOLD_P95_DB: f32 = -100.0;
const HIRES_FLAT_MAX_SPREAD_DB: f32 = 3.0;
const HIRES_FLAT_MAX_TILT_DB: f32 = 4.0;
const HIRES_FLAT_MAX_PEAK_OVER_MEAN_DB: f32 = 20.0;
pub const HIRES_UPSAMPLE_SUSPECT_DROP_DB: f32 = 18.0;
pub const HIRES_UPSAMPLE_WARNING_DROP_DB: f32 = 14.0;
/// A lossy file whose wall sits this far under its bitrate's expected
/// cutoff is Suspect of being re-encoded from a lower bitrate.
pub const LOSSY_SUSPECT_MARGIN_HZ: f32 = 1500.0;
pub const LOSSY_WARNING_MARGIN_HZ: f32 = 700.0;
/// Cap on the expected cutoff when raised from a verified LAME header
/// lowpass (e.g. V0 declares 22.1 kHz, capped here so genuine 19.5 to 20 kHz
/// masters still pass while 18.6 to 18.85 kHz 192 kbps walls are caught).
pub const LAME_EXPECTED_CAP_HZ: f32 = 19_600.0;
/// Two-step re-encode shelf inside a high-bitrate (>= 224 kbps) lossy file
/// whose outer wall sits at 19 kHz or above (e.g. 192 -> 320 kbps MP3).
const REENCODE_MIN_BITRATE_KBPS: u32 = 224;
const REENCODE_OUTER_MIN_HZ: f32 = 19_000.0;
const REENCODE_SHELF_MIN_HZ: f32 = 700.0;
const REENCODE_SHELF_MAX_HZ: f32 = 3_000.0;
const REENCODE_STEP_MAX_HZ: f32 = 19_200.0;
const REENCODE_SHELF_BELOW_DB: f32 = 14.0;
const REENCODE_SHELF_PEAK_BELOW_DB: f32 = 10.0;
const REENCODE_SHELF_OVER_FLOOR_DB: f32 = 8.0;
const REENCODE_SHELF_MAX_SPREAD_DB: f32 = 4.0;
/// Opus 20 kHz step preserved inside a high-bitrate 48 kHz MP3 or AAC file.
const OPUS_LOSSY_MIN_STEP_DB: f32 = 12.0;
const OPUS_LOSSY_TOLERANCE_HZ: f32 = 200.0;
const OPUS_LOSSY_SHARPNESS: f32 = 0.72;
const OPUS_LOSSY_AAC_FLOOR_HI_HZ: f32 = 20_950.0;
const OPUS_LOSSY_MP3_FLOOR_HI_HZ: f32 = 22_500.0;
const OPUS_LOSSY_DEEP_STEP_DB: f32 = 25.0;
const OPUS_LOSSY_DEEP_MAX_SPREAD_DB: f32 = 3.5;
/// Pre-wall roll-off thresholds protecting genuinely low-passed / dark
/// material encoded honestly at high bitrates (where the outer encoder drops
/// an already-quiet tail near 16 to 19 kHz).
const ROLLOFF_BELOW_MAX_DB: f32 = -76.0;
const ROLLOFF_REF_DROP_DB: f32 = 28.0;
const ROLLOFF_MID_DROP_DB: f32 = 20.0;
const ROLLOFF_SLOPE_MIN_DB_PER_OCT: f32 = 38.0;
const ROLLOFF_DEEP_BELOW_MAX_DB: f32 = -95.0;
const ROLLOFF_DEEP_REF_DROP_DB: f32 = 22.0;
const ROLLOFF_DEEP_MID_DROP_DB: f32 = 18.0;
const ROLLOFF_DEEP_SLOPE_MIN_DB_PER_OCT: f32 = 28.0;

/// Without a wall, a judgement from how far content reaches needs the
/// program (1-8 kHz) at least this loud; near-silent interludes are
/// Inconclusive.
pub const MIN_PROGRAM_DB: f32 = -75.0;

/// Content edge this far above a wall means the band above isn't empty.
pub const SPORADIC_CONTENT_MARGIN_HZ: f32 = 1500.0;

/// How far the peak-hold must rise over the floor above a wall to count as
/// real content rather than a stationary noise or dither floor.
pub const SPORADIC_OVER_FLOOR_DB: f32 = 12.0;

/// Kept clear of Nyquist, where resampler roll-off and FFT edge effects live.
const TOP_GUARD_HZ: f32 = 150.0;

/// The lowest cutoff a lossy encoder normally leaves at a bitrate, from
/// LAME 3.100's lowpass table, common AAC encoders, libopus's band edges and
/// libvorbis's lowpass table, less tolerance for other encoders and for
/// variable bitrates. `None` below 112 kbps (96 for Opus), where cutoffs vary
/// too widely.
pub fn expected_lossy_cutoff_hz(format: AudioFormat, bitrate_kbps: u32) -> Option<f32> {
    match format {
        // Opus codes music up to its last band edge, 20 kHz, at these rates.
        AudioFormat::Opus => return (bitrate_kbps >= 96).then_some(19_500.0),
        // libvorbis low-passes at 17.2 kHz (q3, about 112 kbps), 18.9 kHz
        // (q4, 128) and 20.1 kHz (q5, 160), and not at all from q6 (192).
        AudioFormat::Vorbis => {
            return match bitrate_kbps {
                192.. => Some(19_800.0),
                160..=191 => Some(18_800.0),
                112..=159 => Some(17_000.0),
                _ => None,
            };
        }
        _ => {}
    }
    let mp3 = match bitrate_kbps {
        288.. => 19_500.0,
        224..=287 => 18_800.0,
        176..=223 => 17_800.0,
        144..=175 => 16_800.0,
        112..=143 => 15_500.0,
        _ => return None,
    };
    // AAC encoders low-pass a little lower than LAME at the same bitrate.
    Some(if format == AudioFormat::Aac {
        mp3 - 500.0
    } else {
        mp3
    })
}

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

/// Effective expected lossy cutoff, factoring in a verified MP3 LAME header
/// lowpass when present. Never lowers the bitrate table's expectation: a
/// 32 kHz 320 kbps MP3 made from a 96 kbps source writes a 16 kHz LAME
/// lowpass at its Nyquist, which is itself evidence of the 96 kbps origin.
pub(crate) fn effective_lossy_cutoff_hz(
    format: AudioFormat,
    bitrate_kbps: u32,
    lame_lowpass_hz: Option<u32>,
) -> Option<f32> {
    let base = expected_lossy_cutoff_hz(format, bitrate_kbps)?;
    if format == AudioFormat::Mp3
        && let Some(lp) = lame_lowpass_hz
    {
        let lp_hz = lp as f32;
        if lp_hz >= LAME_EXPECTED_CAP_HZ && base < LAME_EXPECTED_CAP_HZ {
            return Some(LAME_EXPECTED_CAP_HZ);
        }
    }
    Some(base)
}

/// Expected frequency ceiling for a container/bitrate, paired with a short
/// human-readable label for spectrogram overlays.
pub(crate) fn expected_ceiling(
    format: AudioFormat,
    sample_rate: u32,
    bitrate_kbps: Option<u32>,
    lame_lowpass_hz: Option<u32>,
) -> Option<(f32, String)> {
    match format {
        AudioFormat::Mp3 | AudioFormat::Aac | AudioFormat::Opus | AudioFormat::Vorbis => {
            let kbps = bitrate_kbps?;
            let hz = effective_lossy_cutoff_hz(format, kbps, lame_lowpass_hz)?;
            let codec = container_name(format);
            let label = match (format, lame_lowpass_hz) {
                (AudioFormat::Mp3, Some(lp)) => {
                    format!("{kbps} kbps {codec} (LAME {:.1} kHz)", lp as f32 / 1000.0)
                }
                _ => format!("{kbps} kbps {codec}"),
            };
            Some((hz, label))
        }
        AudioFormat::Flac | AudioFormat::Wav | AudioFormat::Aiff | AudioFormat::Alac => {
            if sample_rate >= HIRES_MIN_RATE_HZ {
                let khz = sample_rate as f32 / 1000.0;
                Some((HIRES_CONTENT_MIN_HZ, format!("{khz:.1} kHz hi-res")))
            } else {
                let khz = sample_rate as f32 / 1000.0;
                Some((PASS_MIN_HZ, format!("{khz:.1} kHz lossless")))
            }
        }
        AudioFormat::Other => None,
    }
}

/// What the container declares, for context.
#[derive(Debug, Clone)]
pub(crate) struct Context {
    pub format: AudioFormat,
    pub sample_rate: u32,
    pub bitrate_kbps: Option<u32>,
    pub frame_grid: FrameGridCheck,
    pub lame_lowpass_hz: Option<u32>,
}

#[derive(Debug, Clone)]
pub(crate) struct Judgement {
    pub verdict: QualityVerdict,
    pub confidence: Option<f32>,
    pub cutoff_hz: Option<f32>,
    pub reason: String,
    pub features: SpectralFeatures,
}

/// The smoothed spectrum and peak-hold on a common [`GRID_HZ`] grid.
struct Grid {
    smooth: Vec<f32>,
    hold: Vec<f32>,
    top_hz: f32,
}

impl Grid {
    fn new(summary: &Summary) -> Self {
        let bins = summary.mean_db.len();
        let nyquist = summary.sample_rate as f32 / 2.0;
        let points = (nyquist / GRID_HZ) as usize + 1;
        let half = SMOOTH_HZ / 2.0;
        let mut window = Vec::new();
        let smooth = (0..points)
            .map(|g| {
                let f = g as f32 * GRID_HZ;
                let lo = (((f - half) / summary.bin_hz).round().max(0.0) as usize).min(bins - 1);
                let hi = (((f + half) / summary.bin_hz).round() as usize).min(bins - 1);
                window.clear();
                window.extend_from_slice(&summary.mean_db[lo..=hi]);
                median(&mut window)
            })
            .collect();
        let hold = (0..points)
            .map(|g| {
                let band = (g as f32 * GRID_HZ / summary.band_hz) as usize;
                summary.hold_db[band.min(summary.hold_db.len() - 1)]
            })
            .collect();
        Self {
            smooth,
            hold,
            top_hz: nyquist - TOP_GUARD_HZ,
        }
    }

    fn range(&self, lo_hz: f32, hi_hz: f32) -> std::ops::RangeInclusive<usize> {
        let lo = (lo_hz.max(0.0) / GRID_HZ).ceil() as usize;
        let hi = ((hi_hz.min(self.top_hz) / GRID_HZ).floor() as usize).min(self.smooth.len() - 1);
        lo..=hi
    }

    fn mean(&self, lo_hz: f32, hi_hz: f32) -> Option<f32> {
        let values = self.smooth.get(self.range(lo_hz, hi_hz))?;
        (!values.is_empty()).then(|| values.iter().sum::<f32>() / values.len() as f32)
    }

    fn max(values: Option<&[f32]>) -> Option<f32> {
        values
            .filter(|v| !v.is_empty())
            .map(|v| v.iter().copied().fold(f32::NEG_INFINITY, f32::max))
    }

    fn median_of(values: Option<&[f32]>) -> Option<f32> {
        let values = values.filter(|v| !v.is_empty())?;
        Some(median(&mut values.to_vec()))
    }

    fn at(&self, hz: f32) -> f32 {
        let index = ((hz / GRID_HZ).round().max(0.0) as usize).min(self.smooth.len() - 1);
        self.smooth[index]
    }

    /// Scans for the lowest wall at or above `scan_lo_hz` that passes the
    /// "nothing comes back" tests.
    fn find_wall(&self, scan_lo_hz: f32) -> Option<Wall> {
        let last = self.top_hz - 550.0;
        let mut g = (scan_lo_hz / GRID_HZ).ceil() as usize;
        while (g as f32) * GRID_HZ <= last {
            let drop = self.drop_at(g as f32 * GRID_HZ);
            if drop.is_none_or(|d| d < FLAT_FLOOR_MIN_DROP_DB) {
                g += 1;
                continue;
            }
            // Walk the cluster of candidates and take its strongest point.
            let mut best = (g, drop.unwrap_or(0.0));
            let mut next = g + 1;
            while (next as f32) * GRID_HZ <= last {
                match self.drop_at(next as f32 * GRID_HZ) {
                    Some(d) if d >= FLAT_FLOOR_MIN_DROP_DB => {
                        if d > best.1 {
                            best = (next, d);
                        }
                        next += 1;
                    }
                    _ => break,
                }
            }
            if let Some(wall) = self.measure_wall(best.0 as f32 * GRID_HZ) {
                return Some(wall);
            }
            g = next;
        }
        None
    }

    fn drop_at(&self, f: f32) -> Option<f32> {
        let below = self.mean(f - 1000.0, f - 250.0)?;
        let above = self.mean(f + 250.0, (f + 1000.0).min(self.top_hz))?;
        Some(below - above)
    }

    fn measure_wall(&self, peak_hz: f32) -> Option<Wall> {
        let below = self.mean(peak_hz - 1000.0, peak_hz - 250.0)?;
        let above = self.mean(peak_hz + 250.0, (peak_hz + 1000.0).min(self.top_hz))?;
        let drop = below - above;
        // A perfectly flat floor all the way to Nyquist is white noise, not
        // music: clipping splatter from decoding a loud MP3 to 16-bit, or
        // dither. A smaller step onto such a floor still counts as a wall.
        let wide_floor = self.smooth.get(self.range(peak_hz + 500.0, self.top_hz))?;
        let flat_floor = wide_floor.len() as f32 * GRID_HZ >= FLAT_FLOOR_MIN_SPAN_HZ
            && std_dev(wide_floor) <= FLAT_FLOOR_MAX_SPREAD_DB;
        if drop < WALL_MIN_DROP_DB && !flat_floor {
            return None;
        }

        // Nothing comes back in the mean (past the transition band, so a
        // LAME-style two-step edge, a 16 kHz step and then a sparse sfb21
        // shelf to 17 kHz, still counts as one wall)...
        let rise = Self::max(self.smooth.get(self.range(peak_hz + 500.0, self.top_hz)))? - above;
        if rise > RETURN_MAX_DB {
            return None;
        }
        // ...or in the peak-hold.
        let hold_below =
            Self::median_of(self.hold.get(self.range(peak_hz - 1500.0, peak_hz - 250.0)))?;
        let hold_above =
            Self::max(self.hold.get(self.range(peak_hz + 500.0, self.top_hz))).unwrap_or(FLOOR_DB);
        let hold_gap = hold_below - hold_above;
        let min_gap = if flat_floor {
            FLAT_FLOOR_MIN_DROP_DB - 2.0
        } else {
            HOLD_GAP_MIN_DB
        };
        if hold_gap < min_gap {
            return None;
        }

        // Place the cutoff where the curve crosses halfway down the step.
        let mid = f32::midpoint(below, above);
        let mut cutoff = peak_hz;
        if self.at(cutoff) >= mid {
            while cutoff + GRID_HZ <= peak_hz + 1000.0 && self.at(cutoff + GRID_HZ) >= mid {
                cutoff += GRID_HZ;
            }
        } else {
            while cutoff - GRID_HZ >= peak_hz - 1000.0 && self.at(cutoff) < mid {
                cutoff -= GRID_HZ;
            }
        }

        let upper = self.mean(cutoff - 350.0, cutoff - 150.0)?;
        let lower = self.mean(cutoff + 150.0, cutoff + 350.0)?;
        let octaves = ((cutoff + 250.0) / (cutoff - 250.0)).log2();
        let steepness = (upper - lower) / octaves;

        let floor = self
            .smooth
            .get(self.range(cutoff + 500.0, cutoff + 1500.0))?;
        let floor_spread = std_dev(floor);

        let kind = if steepness >= HARD_STEEPNESS_DB_PER_OCT && floor_spread <= FLOOR_MAX_SPREAD_DB
        {
            WallKind::Hard
        } else if steepness >= SOFT_STEEPNESS_DB_PER_OCT {
            WallKind::Soft
        } else {
            return None;
        };
        Some(Wall {
            kind,
            cutoff_hz: self.step_above_shelf(cutoff, above).unwrap_or(cutoff),
            shelf_end_hz: cutoff,
            drop_db: drop,
            steepness_db_per_oct: steepness,
            floor_spread_db: floor_spread,
            hold_gap_db: hold_gap,
            sporadic_content_to_hz: None,
        })
    }

    /// The sharp step above a faint shelf that ends at `end`, the halfway
    /// point of a wall whose floor sits at `floor`. With a LAME-style
    /// two-step edge, `find_wall` can merge both steps and land halfway down
    /// the shelf-to-floor drop, overstating the low-pass by up to two
    /// kilohertz. The wall's shape (steepness, floor) is still measured at
    /// `end`, so only the reported frequency moves.
    fn step_above_shelf(&self, end: f32, floor: f32) -> Option<f32> {
        let lo = (end - SHELF_MAX_HZ).max(SCAN_MIN_HZ);
        let hi = (end - SHELF_MIN_HZ).min(SHELF_STEP_MAX_HZ);
        if lo > hi {
            return None;
        }
        // Take the lowest step, where the music ends: the shelf can have a
        // sharper drop of its own further up. Neighboring grid points see the
        // same step, so keep the steepest point of the first run of them.
        let mut best: Option<(f32, f32, f32, f32)> = None;
        let mut s = (lo / GRID_HZ).ceil() * GRID_HZ;
        while s <= hi {
            match self.shelf_step_at(s, end, floor) {
                Some((fall, upper, lower)) => {
                    if best.is_none_or(|(_, best_fall, _, _)| fall > best_fall) {
                        best = Some((s, fall, upper, lower));
                    }
                }
                None if best.is_some() => break,
                None => {}
            }
            s += GRID_HZ;
        }
        let (peak, _, upper, lower) = best?;
        let mid = f32::midpoint(upper, lower);
        let mut cutoff = peak;
        if self.at(cutoff) >= mid {
            while cutoff + GRID_HZ <= (peak + 250.0).min(hi) && self.at(cutoff + GRID_HZ) >= mid {
                cutoff += GRID_HZ;
            }
        } else {
            while cutoff - GRID_HZ >= (peak - 250.0).max(lo) && self.at(cutoff) < mid {
                cutoff -= GRID_HZ;
            }
        }
        Some(cutoff)
    }

    /// Whether `s` is a sharp step from music onto a faint shelf that ends at
    /// `end`: the fall across 200 Hz, and the levels just below and above.
    fn shelf_step_at(&self, s: f32, end: f32, floor: f32) -> Option<(f32, f32, f32)> {
        let upper = self.mean(s - 350.0, s - 150.0)?;
        let lower = self.mean(s + 150.0, (s + 350.0).min(end - 150.0))?;
        let fall = self.at(s - 100.0) - self.at(s + 100.0);
        if upper - lower < STEP_MIN_DB || fall < STEP_SHARPNESS * (upper - lower) {
            return None;
        }
        let music = self.mean(s - 900.0, s - 200.0)?;
        let shelf = self.mean(s + 150.0, end - 150.0)?;
        let shelf_max = Self::max(self.smooth.get(self.range(s + 200.0, end - 150.0)))?;
        (music - shelf >= SHELF_BELOW_DB
            && music - shelf_max >= SHELF_PEAK_BELOW_DB
            && shelf - floor >= SHELF_OVER_FLOOR_DB)
            .then_some((fall, upper, lower))
    }

    /// The Opus fingerprint: a sharp step at 20 kHz onto a floor that stays
    /// flat to the top of the band. Needs at least 1.5 kHz above the edge,
    /// so 44.1 kHz and up.
    fn opus_edge(&self) -> Option<OpusEdge> {
        let floor_lo = OPUS_EDGE_HZ + 250.0;
        if self.top_hz < floor_lo + 1500.0 {
            return None;
        }
        let below = self.mean(OPUS_EDGE_HZ - 700.0, OPUS_EDGE_HZ - 150.0)?;
        let floor = self.smooth.get(self.range(floor_lo, self.top_hz))?;
        let above = floor.iter().sum::<f32>() / floor.len() as f32;
        let step_db = below - above;
        let half = floor.len() / 2;
        let tilt_db = floor[..half].iter().sum::<f32>() / half as f32
            - floor[half..].iter().sum::<f32>() / (floor.len() - half) as f32;
        if !(OPUS_MIN_STEP_DB..=OPUS_MAX_STEP_DB).contains(&step_db) {
            return None;
        }
        let floor_spread_db = std_dev(floor);
        if floor_spread_db > OPUS_FLOOR_MAX_SPREAD_DB || tilt_db.abs() > OPUS_FLOOR_MAX_TILT_DB {
            return None;
        }
        // Sharp: most of the fall happens right at the edge.
        if self.at(OPUS_EDGE_HZ - 200.0) - self.at(OPUS_EDGE_HZ + 300.0) < OPUS_SHARPNESS * step_db
        {
            return None;
        }
        let mid = f32::midpoint(below, above);
        let mut edge_hz = OPUS_EDGE_HZ - 500.0;
        while edge_hz < OPUS_EDGE_HZ + 500.0 && self.at(edge_hz) >= mid {
            edge_hz += GRID_HZ;
        }
        ((edge_hz - OPUS_EDGE_HZ).abs() <= OPUS_EDGE_TOLERANCE_HZ).then_some(OpusEdge {
            edge_hz,
            step_db,
            floor_spread_db,
        })
    }

    /// Detects an Opus 20 kHz band-edge step preserved inside a high-bitrate
    /// 48 kHz MP3 or AAC file. Uses a narrower floor window for AAC
    /// (20.35 to 20.95 kHz, below FFmpeg AAC's 21 kHz cutoff) and a wider
    /// window for MP3 (20.35 to 22.5 kHz, ruling out LAME 320's 20.5 kHz
    /// lowpass).
    fn opus_edge_lossy(&self, format: AudioFormat) -> Option<OpusEdge> {
        let floor_lo = OPUS_EDGE_HZ + 350.0;
        let floor_hi = match format {
            AudioFormat::Aac => OPUS_LOSSY_AAC_FLOOR_HI_HZ,
            AudioFormat::Mp3 => OPUS_LOSSY_MP3_FLOOR_HI_HZ,
            _ => return None,
        };
        if self.top_hz < floor_hi {
            return None;
        }
        let below = self.mean(OPUS_EDGE_HZ - 700.0, OPUS_EDGE_HZ - 150.0)?;
        let floor = self.smooth.get(self.range(floor_lo, floor_hi))?;
        if floor.len() < 6 {
            return None;
        }
        let above = floor.iter().sum::<f32>() / floor.len() as f32;
        let step_db = below - above;
        if !(OPUS_LOSSY_MIN_STEP_DB..=OPUS_MAX_STEP_DB).contains(&step_db) {
            return None;
        }
        // Reject tracks already rolling off steeply before 20 kHz.
        if let Some(pre) = self.mean(18_500.0, 19_200.0)
            && pre - below > 0.5 * step_db
        {
            return None;
        }
        let sharp = self.at(OPUS_EDGE_HZ - 200.0) - self.at(OPUS_EDGE_HZ + 350.0);
        if sharp < OPUS_LOSSY_SHARPNESS * step_db {
            return None;
        }
        let mid = f32::midpoint(below, above);
        let mut edge_hz = OPUS_EDGE_HZ - 500.0;
        while edge_hz < OPUS_EDGE_HZ + 500.0 && self.at(edge_hz) >= mid {
            edge_hz += GRID_HZ;
        }
        if (edge_hz - OPUS_EDGE_HZ).abs() > OPUS_LOSSY_TOLERANCE_HZ {
            return None;
        }
        let floor_spread_db = std_dev(floor);
        if step_db < OPUS_LOSSY_DEEP_STEP_DB {
            let half = floor.len() / 2;
            let tilt_db = floor[..half].iter().sum::<f32>() / half as f32
                - floor[half..].iter().sum::<f32>() / (floor.len() - half) as f32;
            if floor_spread_db > OPUS_FLOOR_MAX_SPREAD_DB || tilt_db.abs() > OPUS_FLOOR_MAX_TILT_DB
            {
                return None;
            }
        } else {
            let post = self
                .smooth
                .get(self.range(OPUS_EDGE_HZ + 500.0, floor_hi))?;
            if post.len() < 4 || std_dev(post) > OPUS_LOSSY_DEEP_MAX_SPREAD_DB {
                return None;
            }
        }
        Some(OpusEdge {
            edge_hz,
            step_db,
            floor_spread_db,
        })
    }

    /// Scans below a high-bitrate lossy file's outer lowpass wall (`end >= 19 kHz`)
    /// for an inner encoder's cliff onto a flat shelf (such as a 192 kbps MP3
    /// at 18.6 kHz re-encoded to 320 kbps MP3 at 20.1 kHz). Returns
    /// `(cutoff_hz, step_drop_db, step_steepness_db_per_oct)`.
    fn reencode_step_above_shelf(&self, end: f32) -> Option<(f32, f32, f32)> {
        let floor = self.mean(end + 250.0, (end + 1000.0).min(self.top_hz))?;
        let lo = (end - REENCODE_SHELF_MAX_HZ).max(SCAN_MIN_HZ);
        let hi = (end - REENCODE_SHELF_MIN_HZ).min(REENCODE_STEP_MAX_HZ);
        if lo > hi {
            return None;
        }
        let mut best: Option<(f32, f32, f32, f32, f32)> = None;
        let mut s = (lo / GRID_HZ).ceil() * GRID_HZ;
        while s <= hi {
            let hit = (|| {
                let upper = self.mean(s - 350.0, s - 150.0)?;
                let lower = self.mean(s + 150.0, (s + 350.0).min(end - 150.0))?;
                let fall = self.at(s - 100.0) - self.at(s + 100.0);
                if upper - lower < STEP_MIN_DB || fall < STEP_SHARPNESS * (upper - lower) {
                    return None;
                }
                let music = self.mean(s - 900.0, s - 200.0)?;
                let shelf = self.mean(s + 150.0, end - 150.0)?;
                let shelf_max = Self::max(self.smooth.get(self.range(s + 200.0, end - 150.0)))?;
                let shelf_vals = self.smooth.get(self.range(s + 250.0, end - 250.0))?;
                (music - shelf >= REENCODE_SHELF_BELOW_DB
                    && music - shelf_max >= REENCODE_SHELF_PEAK_BELOW_DB
                    && shelf - floor >= REENCODE_SHELF_OVER_FLOOR_DB
                    && std_dev(shelf_vals) <= REENCODE_SHELF_MAX_SPREAD_DB)
                    .then_some((fall, upper, lower, music - shelf))
            })();
            match hit {
                Some((fall, upper, lower, drop_db)) => {
                    if best.is_none_or(|(_, best_fall, _, _, _)| fall > best_fall) {
                        best = Some((s, fall, upper, lower, drop_db));
                    }
                }
                None if best.is_some() => break,
                None => {}
            }
            s += GRID_HZ;
        }
        let (peak, _, upper, lower, drop_db) = best?;
        let mid = f32::midpoint(upper, lower);
        let mut cutoff = peak;
        if self.at(cutoff) >= mid {
            while cutoff + GRID_HZ <= (peak + 250.0).min(hi) && self.at(cutoff + GRID_HZ) >= mid {
                cutoff += GRID_HZ;
            }
        } else {
            while cutoff - GRID_HZ >= (peak - 250.0).max(lo) && self.at(cutoff) < mid {
                cutoff -= GRID_HZ;
            }
        }
        let octaves = ((cutoff + 250.0) / (cutoff - 250.0)).log2();
        let steepness = (upper - lower) / octaves;
        Some((cutoff, drop_db, steepness))
    }

    /// True when the spectrum has already rolled off steeply before `cutoff_hz`,
    /// leaving a very quiet tail that an honest high-bitrate encoder drops near
    /// 16 to 19 kHz (such as a track low-passed at 12 kHz).
    fn is_pre_rolled_off(&self, cutoff_hz: f32) -> bool {
        let Some(reference) = self.mean(1000.0, 8000.0) else {
            return false;
        };
        let Some(below) = self.mean(cutoff_hz - 1500.0, cutoff_hz - 400.0) else {
            return false;
        };
        let Some(mid_high) = self.mean(8000.0, 11_000.0) else {
            return false;
        };
        let dref = reference - below;
        let d8 = mid_high - below;
        let slope = if cutoff_hz >= 14_500.0
            && let Some(m11_12) = self.mean(11_000.0, 12_500.0)
        {
            let octaves = ((cutoff_hz - 950.0) / 11_750.0).log2();
            if octaves > 0.1 {
                (m11_12 - below) / octaves
            } else {
                0.0
            }
        } else {
            0.0
        };
        (below <= ROLLOFF_BELOW_MAX_DB
            && dref >= ROLLOFF_REF_DROP_DB
            && d8 >= ROLLOFF_MID_DROP_DB
            && slope >= ROLLOFF_SLOPE_MIN_DB_PER_OCT)
            || (below <= ROLLOFF_DEEP_BELOW_MAX_DB
                && dref >= ROLLOFF_DEEP_REF_DROP_DB
                && d8 >= ROLLOFF_DEEP_MID_DROP_DB
                && slope >= ROLLOFF_DEEP_SLOPE_MIN_DB_PER_OCT)
    }

    /// Measures the ultrasonic band above 25.5 kHz in a hi-res container to
    /// distinguish genuine ultrasonic content from an empty band or flat
    /// white clipping splatter left by upsampling loud CD/48 kHz audio.
    fn hires_ultrasonic(&self) -> Option<HiresUltrasonic> {
        if self.top_hz < HIRES_ULTRA_LO_HZ + HIRES_ULTRA_MIN_SPAN_HZ {
            return None;
        }
        let ultra_range = self.range(HIRES_ULTRA_LO_HZ, self.top_hz);
        let ultra_smooth = self.smooth.get(ultra_range.clone())?;
        let ultra_hold = self.hold.get(ultra_range)?;
        if ultra_smooth.len() < 16 || ultra_hold.is_empty() {
            return None;
        }
        let ultra_mean = ultra_smooth.iter().sum::<f32>() / ultra_smooth.len() as f32;
        let ultra_sd = std_dev(ultra_smooth);
        let mid_u = f32::midpoint(HIRES_ULTRA_LO_HZ, self.top_hz);
        let ultra_tilt = self.mean(HIRES_ULTRA_LO_HZ, mid_u)? - self.mean(mid_u, self.top_hz)?;
        let mut sorted_hold = ultra_hold.to_vec();
        sorted_hold.sort_by(f32::total_cmp);
        let p95_idx = ((sorted_hold.len() - 1) * 95) / 100;
        let ultra_hold_p95 = sorted_hold[p95_idx];

        let pass_44 = self.mean(19_000.0, 21_200.0)?;
        let stop_44 = self.mean(25_000.0, 29_000.0)?;
        let pass_48 = self.mean(20_500.0, 23_200.0)?;
        let stop_48 = self.mean(25_500.0, 29_500.0)?;
        let drop_44 = pass_44 - stop_44;
        let drop_48 = pass_48 - stop_48;
        // Also check a 20 kHz MP3/lossy cutoff upsampled to hi-res (where
        // 19..21.2 kHz straddles the 20 kHz cliff). Requiring a localized
        // drop across 20 kHz (17.5..19.6 -> 20.5..22.5) distinguishes a
        // 20 kHz encoder wall from a smooth analog roll-off.
        let drop_20 = (|| {
            let pass_20 = self.mean(17_500.0, 19_600.0)?;
            let post_20 = self.mean(20_500.0, 22_500.0)?;
            let local_20 = pass_20 - post_20;
            let ultra_20 = pass_20 - stop_44;
            (local_20 >= HIRES_UPSAMPLE_WARNING_DROP_DB).then_some(local_20.min(ultra_20))
        })()
        .unwrap_or(0.0);
        let (nyquist_drop_db, nyquist_edge_hz) = if drop_20 >= drop_44 && drop_20 >= drop_48 {
            (drop_20, 20_000.0)
        } else if drop_44 >= drop_48 {
            (drop_44, 22_050.0)
        } else {
            (drop_48, 24_000.0)
        };
        let empty = ultra_mean < HIRES_EMPTY_MEAN_DB && ultra_hold_p95 < HIRES_EMPTY_HOLD_P95_DB;
        let flat_splatter = ultra_sd <= HIRES_FLAT_MAX_SPREAD_DB
            && ultra_tilt.abs() <= HIRES_FLAT_MAX_TILT_DB
            && (ultra_hold_p95 - ultra_mean) <= HIRES_FLAT_MAX_PEAK_OVER_MEAN_DB;
        Some(HiresUltrasonic {
            empty,
            flat_splatter,
            ultra_hold_p95,
            nyquist_drop_db,
            nyquist_edge_hz,
        })
    }

    fn content_edge(&self) -> Option<f32> {
        let top = self.range(0.0, self.top_hz);
        let top_index = *top.end();
        (0..=top_index)
            .rev()
            .find(|&g| self.hold[g] >= CONTENT_MIN_DB)
            .map(|g| g as f32 * GRID_HZ)
    }

    /// Highest frequency above a wall at `cutoff` where the peak-hold rises
    /// clearly over the floor's own level. A stationary floor, such as the
    /// noise-shaped dither a 16-bit conversion adds (often -80 dB per bin
    /// near 20 kHz), has a peak-hold barely above its mean; passages of
    /// real treble stand [`SPORADIC_OVER_FLOOR_DB`] or more above it.
    fn sporadic_edge(&self, cutoff: f32) -> Option<f32> {
        let floor = self.mean(cutoff + 500.0, self.top_hz)?;
        let threshold = CONTENT_MIN_DB.max(floor + SPORADIC_OVER_FLOOR_DB);
        let range = self.range(cutoff + 500.0, self.top_hz);
        range
            .rev()
            .find(|&g| self.hold[g] >= threshold)
            .map(|g| g as f32 * GRID_HZ)
    }

    fn has_content_above(&self, hz: f32) -> bool {
        Self::max(self.hold.get(self.range(hz, self.top_hz))).is_some_and(|v| v >= CONTENT_MIN_DB)
    }
}

/// Summary of the ultrasonic band (> 25.5 kHz) in a hi-res file.
#[derive(Debug, Clone, Copy)]
struct HiresUltrasonic {
    empty: bool,
    flat_splatter: bool,
    ultra_hold_p95: f32,
    nyquist_drop_db: f32,
    nyquist_edge_hz: f32,
}

fn median(values: &mut [f32]) -> f32 {
    if values.is_empty() {
        return FLOOR_DB;
    }
    let mid = values.len() / 2;
    *values.select_nth_unstable_by(mid, f32::total_cmp).1
}

fn std_dev(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let n = values.len() as f32;
    let mean = values.iter().sum::<f32>() / n;
    (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt()
}

fn clamp01(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

/// How strongly a wall looks like an encoder low-pass, from 0 to 1.
fn wall_strength(wall: &Wall) -> f32 {
    let steep = clamp01(
        (wall.steepness_db_per_oct - HARD_STEEPNESS_DB_PER_OCT)
            / (2.0 * VERY_STEEP_DB_PER_OCT - HARD_STEEPNESS_DB_PER_OCT),
    );
    let drop = clamp01((wall.drop_db - WALL_MIN_DROP_DB) / 30.0);
    let gap = clamp01((wall.hold_gap_db - HOLD_GAP_MIN_DB) / 40.0);
    (steep + drop + gap) / 3.0
}

fn khz(hz: f32) -> String {
    format!("{:.1} kHz", hz / 1000.0)
}

/// A sample rate in kHz without a trailing ".0".
fn khz_exact(rate: u32) -> String {
    format!("{} kHz", f64::from(rate) / 1000.0)
}

fn container_name(format: AudioFormat) -> &'static str {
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
fn likely_origin(wall: &Wall) -> &'static str {
    match wall.shelf_end_hz {
        c if c < SUSPECT_MIN_HZ => "a low-bitrate (96 kbps or less) lossy source",
        c if c < SUSPECT_MAX_HZ => "a 128 kbps MP3 source",
        c if c < 18_300.0 => "a 160 kbps lossy source",
        c if c < 19_200.0 => "a 192 kbps lossy source",
        c if c < 19_900.0 => "a 224 to 256 kbps lossy source",
        _ => "a 256 to 320 kbps lossy source",
    }
}

fn describe_wall(wall: &Wall) -> String {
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

pub(crate) fn judge(summary: &Summary, context: &Context) -> Judgement {
    let grid = Grid::new(summary);
    let is_lossy = matches!(
        context.format,
        AudioFormat::Mp3 | AudioFormat::Aac | AudioFormat::Opus | AudioFormat::Vorbis
    );
    let opus_edge = if is_lossy {
        if context.sample_rate >= 48_000
            && context
                .bitrate_kbps
                .is_some_and(|kbps| kbps >= REENCODE_MIN_BITRATE_KBPS)
        {
            grid.opus_edge_lossy(context.format)
        } else {
            None
        }
    } else if context.sample_rate < HIRES_MIN_RATE_HZ {
        grid.opus_edge()
    } else {
        None
    };
    let mut features = SpectralFeatures {
        reference_db: Grid::median_of(grid.smooth.get(grid.range(1000.0, 8000.0)))
            .unwrap_or(FLOOR_DB),
        treble_db: Grid::median_of(grid.smooth.get(grid.range(11_000.0, 15_000.0)))
            .unwrap_or(FLOOR_DB),
        wall: grid.find_wall(SCAN_MIN_HZ),
        content_edge_hz: grid.content_edge(),
        active_seconds: summary.active_seconds,
        bitrate_kbps: context.bitrate_kbps,
        frame_grid: context.frame_grid.clone(),
        opus_edge,
        lame_lowpass_hz: context.lame_lowpass_hz,
    };
    if let Some(wall) = features.wall.as_mut() {
        wall.sporadic_content_to_hz = grid
            .sporadic_edge(wall.shelf_end_hz)
            .filter(|&edge| edge > wall.shelf_end_hz + SPORADIC_CONTENT_MARGIN_HZ);
    }
    let outcome = if features.active_seconds < MIN_ACTIVE_SECONDS {
        Outcome::inconclusive(format!(
            "Only {:.1} s of audible audio, too little to judge",
            features.active_seconds
        ))
    } else if is_lossy {
        judge_lossy(&grid, &mut features, context)
    } else if context.sample_rate >= HIRES_MIN_RATE_HZ {
        judge_hires(&grid, &features, context)
    } else {
        judge_lossless(&features, context)
    };
    Judgement {
        verdict: outcome.verdict,
        confidence: outcome.confidence,
        cutoff_hz: outcome
            .cutoff_hz
            .or(features.wall.map(|w| w.cutoff_hz))
            .or(features.content_edge_hz),
        reason: outcome.reason,
        features,
    }
}

struct Outcome {
    verdict: QualityVerdict,
    confidence: Option<f32>,
    cutoff_hz: Option<f32>,
    reason: String,
}

impl Outcome {
    fn new(verdict: QualityVerdict, confidence: f32, reason: String) -> Self {
        Self {
            verdict,
            confidence: Some(clamp01(confidence)),
            cutoff_hz: None,
            reason,
        }
    }

    fn inconclusive(reason: String) -> Self {
        Self {
            verdict: QualityVerdict::Inconclusive,
            confidence: None,
            cutoff_hz: None,
            reason,
        }
    }
}

fn full_band_pass(edge: f32, container: &str) -> Outcome {
    Outcome::new(
        QualityVerdict::Pass,
        0.6 + 0.35 * clamp01((edge - PASS_MIN_HZ) / 1000.0),
        format!(
            "Content reaches {} with no encoder cutoff: consistent with a genuine {container}",
            khz(edge)
        ),
    )
}

fn no_wall_inconclusive(features: &SpectralFeatures) -> Outcome {
    if features.reference_db < MIN_PROGRAM_DB {
        return Outcome::inconclusive(format!(
            "The music is too quiet ({:.0} dB program level) to judge without an encoder-style \
             cutoff",
            features.reference_db
        ));
    }
    match features.content_edge_hz {
        Some(edge) if edge >= SCAN_MIN_HZ => Outcome::inconclusive(format!(
            "High frequencies fade out gradually by {} with no encoder-style cutoff: \
             typical of a warm master, vinyl rip, or low-passed mix",
            khz(edge)
        )),
        _ => Outcome::inconclusive(
            "Too little high-frequency energy to judge (bass-heavy or quiet material)".into(),
        ),
    }
}

/// A lossless file whose audio carries a lossy encoder's frame grid.
fn decoded_lossy(
    grid: &FrameGrid,
    features: &SpectralFeatures,
    sample_rate: u32,
    container: &str,
) -> Outcome {
    let segments = match features.frame_grid {
        FrameGridCheck::Searched { segments, .. } => segments,
        FrameGridCheck::NotRun => grid.hits,
    };
    let codec = grid.codec.name();
    // A grid found at another rate than the file's means the decode was
    // resampled before it was saved.
    let (at, resampled) = match grid.resampled_to_hz {
        Some(rate) => (
            format!(" at {}", khz_exact(rate)),
            format!(", resampled to {}", khz_exact(sample_rate)),
        ),
        None => (String::new(), String::new()),
    };
    let detail = match features.wall.filter(|w| w.cutoff_hz < PASS_MIN_HZ) {
        Some(wall) => format!(
            ", with a cutoff at {} typical of {}",
            khz(wall.cutoff_hz),
            likely_origin(&wall)
        ),
        None => match grid.codec {
            LossyCodec::Mp3 => ", probably a V0 or 320 kbps encode, which keeps content to the \
                                top of the band"
                .to_owned(),
            LossyCodec::Aac => ", probably a 256 kbps encode, which keeps content to the top of \
                                the band"
                .to_owned(),
        },
    };
    Outcome::new(
        QualityVerdict::Suspect,
        0.75 + 0.2 * clamp01(grid.hits as f32 / segments.max(1) as f32),
        format!(
            "{codec} frame grid{at} in {} of {segments} sampled passages: decoded from an \
             {codec} file{resampled} and saved as {container}{detail}",
            grid.hits
        ),
    )
}

fn judge_lossless(features: &SpectralFeatures, context: &Context) -> Outcome {
    let container = container_name(context.format);
    if let Some(grid) = features.frame_grid.found() {
        return decoded_lossy(grid, features, context.sample_rate, container);
    }
    if let Some(edge) = features.opus_edge {
        let mut outcome = Outcome::new(
            QualityVerdict::Suspect,
            0.55 + 0.3 * clamp01((edge.step_db - OPUS_MIN_STEP_DB) / 10.0),
            format!(
                "Content stops at {} and only a flat floor {:.0} dB lower reaches above it, the \
                 shape an Opus file leaves: probably decoded from Opus (a YouTube or streaming \
                 rip, for example) and saved as {container}",
                khz(edge.edge_hz),
                edge.step_db
            ),
        );
        outcome.cutoff_hz = Some(edge.edge_hz);
        return outcome;
    }
    if let Some(wall) = features.wall.filter(|w| w.cutoff_hz < PASS_MIN_HZ) {
        let strength = wall_strength(&wall);
        // The bands below describe encoder low-passes, so judge the end of a
        // two-step edge's shelf. The reason still names the visible step.
        let c = wall.shelf_end_hz;
        let described = describe_wall(&wall);
        let origin = likely_origin(&wall);
        let core_band = (SUSPECT_MIN_HZ..SUSPECT_MAX_HZ).contains(&c);
        if let Some(reach) = wall.sporadic_content_to_hz
            && !(wall.kind == WallKind::Hard && core_band)
        {
            return Outcome::new(
                QualityVerdict::Warning,
                0.35 + 0.25 * strength,
                format!(
                    "{described} inside a {container} container, though some passages reach {}: \
                     possibly a high-bitrate lossy source that drops its top band in busy \
                     passages, or the master itself",
                    khz(reach)
                ),
            );
        }
        // A hard wall near 16 kHz in a lossless file stays Suspect even with
        // sporadic energy above it: decoding a loud MP3 to 16-bit clips, and
        // the clipping splatters across the empty band. Confidence drops.
        let (penalty, note) = match wall.sporadic_content_to_hz {
            Some(reach) => (
                0.15,
                format!(
                    " (some passages reach {}, possibly clipping from the decode)",
                    khz(reach)
                ),
            ),
            None => (0.0, String::new()),
        };
        return match wall.kind {
            WallKind::Hard if core_band => Outcome::new(
                QualityVerdict::Suspect,
                0.6 + 0.35 * strength - penalty,
                format!("{described} inside a {container} container: typical of {origin}{note}"),
            ),
            WallKind::Hard
                if (SUSPECT_MAX_HZ..SUSPECT_STEEP_MAX_HZ).contains(&c)
                    && wall.steepness_db_per_oct >= VERY_STEEP_DB_PER_OCT
                    && wall.drop_db >= 30.0
                    && wall.hold_gap_db >= 30.0 =>
            {
                Outcome::new(
                    QualityVerdict::Suspect,
                    0.55 + 0.35 * strength,
                    format!("{described} inside a {container} container: typical of {origin}"),
                )
            }
            WallKind::Hard if c < SUSPECT_MIN_HZ => Outcome::new(
                QualityVerdict::Warning,
                0.4 + 0.3 * strength,
                format!(
                    "{described} inside a {container} container: {origin}, or a deliberately \
                     filtered master"
                ),
            ),
            WallKind::Hard if c >= SUSPECT_STEEP_MAX_HZ && features.frame_grid.clean() => {
                Outcome::new(
                    QualityVerdict::Warning,
                    0.2 + 0.15 * strength,
                    format!(
                        "{described} inside a {container} container, with no MP3 or AAC frame \
                         grid in the audio: probably the master's own low-pass, though an Opus, \
                         Vorbis, or resampled source can't be ruled out"
                    ),
                )
            }
            WallKind::Hard if c >= SUSPECT_STEEP_MAX_HZ => Outcome::new(
                QualityVerdict::Warning,
                0.35 + 0.25 * strength,
                format!(
                    "{described} inside a {container} container: typical of {origin}, though some \
                     genuine masters roll off here too"
                ),
            ),
            WallKind::Hard => Outcome::new(
                QualityVerdict::Warning,
                0.45 + 0.3 * strength,
                format!("{described} inside a {container} container: possibly {origin}"),
            ),
            WallKind::Soft => Outcome::new(
                QualityVerdict::Warning,
                0.3 + 0.2 * strength,
                format!(
                    "{described} inside a {container} container: an AAC-style lossy source or a \
                     steep master EQ"
                ),
            ),
        };
    }
    let reach = features
        .content_edge_hz
        .into_iter()
        .chain(features.wall.map(|w| w.cutoff_hz))
        .fold(0.0_f32, f32::max);
    if reach >= PASS_MIN_HZ {
        return full_band_pass(reach, container);
    }
    no_wall_inconclusive(features)
}

fn judge_hires(grid: &Grid, features: &SpectralFeatures, context: &Context) -> Outcome {
    let container = format!(
        "{:.1} kHz {}",
        context.sample_rate as f32 / 1000.0,
        container_name(context.format)
    );
    if let Some(frame_grid) = features.frame_grid.found() {
        return decoded_lossy(frame_grid, features, context.sample_rate, &container);
    }
    let ultra = grid.hires_ultrasonic();
    let artificial_ultra = ultra.is_some_and(|u| u.empty || u.flat_splatter);
    if let Some(wall) = features.wall.filter(|w| {
        w.kind == WallKind::Hard
            && w.cutoff_hz <= HIRES_CONTENT_MIN_HZ
            && (w.sporadic_content_to_hz.is_none() || artificial_ultra)
    }) {
        let floor_note = if wall.sporadic_content_to_hz.is_some() {
            "and only flat ultrasonic splatter above it"
        } else {
            "and nothing above it"
        };
        let mut reason = format!(
            "{} {floor_note} inside a {container}: upsampled from CD-rate audio",
            describe_wall(&wall)
        );
        if wall.cutoff_hz < PASS_MIN_HZ {
            reason.push_str(&format!(
                ", and the cutoff is typical of {}",
                likely_origin(&wall)
            ));
        }
        return Outcome::new(
            QualityVerdict::Suspect,
            0.65 + 0.3 * wall_strength(&wall),
            reason,
        );
    }
    if let Some(u) = ultra {
        if artificial_ultra && u.nyquist_drop_db >= HIRES_UPSAMPLE_SUSPECT_DROP_DB {
            let floor_kind = if u.empty {
                "an empty ultrasonic band"
            } else {
                "a flat ultrasonic noise floor (typical of clipping splatter from upsampling)"
            };
            let mut outcome = Outcome::new(
                QualityVerdict::Suspect,
                0.6 + 0.3 * clamp01((u.nyquist_drop_db - HIRES_UPSAMPLE_SUSPECT_DROP_DB) / 25.0),
                format!(
                    "Content drops {:.0} dB across {} onto {floor_kind} inside a {container}: \
                     upsampled from CD-rate audio",
                    u.nyquist_drop_db,
                    khz(u.nyquist_edge_hz)
                ),
            );
            outcome.cutoff_hz = Some(u.nyquist_edge_hz);
            return outcome;
        }
        if artificial_ultra && u.nyquist_drop_db >= HIRES_UPSAMPLE_WARNING_DROP_DB {
            let mut outcome = Outcome::new(
                QualityVerdict::Warning,
                0.45 + 0.2 * clamp01((u.nyquist_drop_db - HIRES_UPSAMPLE_WARNING_DROP_DB) / 10.0),
                format!(
                    "Content drops {:.0} dB across {} onto a flat ultrasonic floor inside a \
                     {container}: possibly upsampled from CD-rate audio",
                    u.nyquist_drop_db,
                    khz(u.nyquist_edge_hz)
                ),
            );
            outcome.cutoff_hz = Some(u.nyquist_edge_hz);
            return outcome;
        }
        if !u.empty && u.ultra_hold_p95 >= CONTENT_MIN_DB {
            let edge = features.content_edge_hz.unwrap_or(HIRES_CONTENT_MIN_HZ);
            return Outcome::new(
                QualityVerdict::Pass,
                0.7 + 0.25 * clamp01((edge - HIRES_CONTENT_MIN_HZ) / 10_000.0),
                format!(
                    "Content reaches {} inside a {container}: genuine hi-res",
                    khz(edge)
                ),
            );
        }
    } else if grid.has_content_above(HIRES_CONTENT_MIN_HZ) {
        let edge = features.content_edge_hz.unwrap_or(HIRES_CONTENT_MIN_HZ);
        return Outcome::new(
            QualityVerdict::Pass,
            0.7 + 0.25 * clamp01((edge - HIRES_CONTENT_MIN_HZ) / 10_000.0),
            format!(
                "Content reaches {} inside a {container}: genuine hi-res",
                khz(edge)
            ),
        );
    }
    let edge = features.content_edge_hz.unwrap_or(0.0);
    Outcome::new(
        QualityVerdict::Warning,
        0.4,
        format!(
            "Very little content above {} inside a {container}: possibly upsampled, or a \
             recording that rolls off early",
            khz(edge.max(SCAN_MIN_HZ))
        ),
    )
}

fn judge_lossy(grid: &Grid, features: &mut SpectralFeatures, context: &Context) -> Outcome {
    let codec = container_name(context.format);
    let Some(kbps) = context.bitrate_kbps else {
        return Outcome::inconclusive(format!(
            "{codec} bitrate unknown, so there's nothing to compare the cutoff with"
        ));
    };
    let label = format!("{kbps} kbps {codec}");
    if let Some(frame_grid) = features.frame_grid.found() {
        let segments = match features.frame_grid {
            FrameGridCheck::Searched { segments, .. } => segments,
            FrameGridCheck::NotRun => frame_grid.hits,
        };
        let origin_desc = if context.format == AudioFormat::Aac
            && frame_grid.codec == LossyCodec::Aac
        {
            format!(
                "Both sine and KBD AAC frame grids confirmed in {} of {segments} sampled passages \
                 inside a {label}: re-encoded from another AAC encoder",
                frame_grid.hits
            )
        } else {
            let inner = frame_grid.codec.name();
            format!(
                "{inner} frame grid in {} of {segments} sampled passages inside a {label}: \
                 re-encoded from an {inner} file",
                frame_grid.hits
            )
        };
        let detail = match features.wall {
            Some(wall)
                if effective_lossy_cutoff_hz(context.format, kbps, context.lame_lowpass_hz)
                    .is_some_and(|exp| wall.cutoff_hz < exp - LOSSY_WARNING_MARGIN_HZ) =>
            {
                format!(", with a cutoff at {}", khz(wall.cutoff_hz))
            }
            _ => String::new(),
        };
        return Outcome::new(
            QualityVerdict::Suspect,
            0.7 + 0.25 * clamp01(frame_grid.hits as f32 / segments.max(1) as f32),
            format!("{origin_desc}{detail}"),
        );
    }
    if let Some(edge) = features.opus_edge {
        let verdict = if edge.step_db >= OPUS_MIN_STEP_DB {
            QualityVerdict::Suspect
        } else {
            QualityVerdict::Warning
        };
        let mut outcome = Outcome::new(
            verdict,
            if verdict == QualityVerdict::Suspect {
                0.55 + 0.3 * clamp01((edge.step_db - OPUS_MIN_STEP_DB) / 10.0)
            } else {
                0.45
            },
            format!(
                "Content stops at {} and only a flat floor {:.0} dB lower reaches above it \
                 inside a {label}, the shape an Opus file leaves: re-encoded from Opus",
                khz(edge.edge_hz),
                edge.step_db
            ),
        );
        outcome.cutoff_hz = Some(edge.edge_hz);
        return outcome;
    }
    let Some(expected) = effective_lossy_cutoff_hz(context.format, kbps, context.lame_lowpass_hz)
    else {
        let cutoff = features
            .wall
            .map(|w| w.cutoff_hz)
            .or(features.content_edge_hz);
        return Outcome::new(
            QualityVerdict::Pass,
            0.5,
            match cutoff {
                Some(c) => format!("Cutoff at {} is normal for a {label}", khz(c)),
                None => format!("Nothing unusual for a {label}"),
            },
        );
    };
    // Look for an inner re-encode shelf (e.g. 192 -> 320 kbps MP3) sitting
    // below the outer encoder's own >= 19 kHz lowpass wall.
    let mut reencode_inner_step = false;
    if kbps >= REENCODE_MIN_BITRATE_KBPS
        && let Some(wall) = features.wall.as_mut()
        && wall.cutoff_hz >= REENCODE_OUTER_MIN_HZ
        && let Some((step_cutoff, step_drop_db, step_steepness)) =
            grid.reencode_step_above_shelf(wall.shelf_end_hz)
    {
        wall.cutoff_hz = step_cutoff;
        wall.drop_db = step_drop_db;
        wall.steepness_db_per_oct = step_steepness;
        wall.kind = if step_steepness >= HARD_STEEPNESS_DB_PER_OCT {
            WallKind::Hard
        } else {
            WallKind::Soft
        };
        reencode_inner_step = true;
    }
    if let Some(wall) = features.wall {
        // A step at 16 kHz and a shelf up to the low-pass this bitrate uses
        // is an ordinary encode in one pass: only the low-pass counts then.
        // An inner re-encode shelf above 17 kHz is judged by the step itself.
        let c = if !reencode_inner_step && wall.shelf_end_hz >= expected {
            wall.shelf_end_hz
        } else {
            wall.cutoff_hz
        };
        let strength = wall_strength(&wall);
        let described = describe_wall(&wall);
        if c < expected - LOSSY_WARNING_MARGIN_HZ && grid.is_pre_rolled_off(c) {
            return Outcome::inconclusive(format!(
                "High frequencies roll off steeply before {} inside a {label}: consistent with a \
                 low-passed or dark master rather than a lower-bitrate re-encode",
                khz(c)
            ));
        }
        if let Some(reach) = wall.sporadic_content_to_hz {
            // A dead-flat floor all the way to Nyquist (<= 1.2 dB spread) is
            // clipping splatter from decoding a loud lower-bitrate file, not
            // sporadic musical treble.
            let flat_splatter_floor = wall.floor_spread_db <= 1.2
                && grid
                    .smooth
                    .get(grid.range(wall.shelf_end_hz + 500.0, grid.top_hz))
                    .is_some_and(|floor| {
                        floor.len() as f32 * GRID_HZ >= FLAT_FLOOR_MIN_SPAN_HZ
                            && std_dev(floor) <= 1.2
                    });
            if !flat_splatter_floor {
                if c < expected - LOSSY_SUSPECT_MARGIN_HZ {
                    return Outcome::new(
                        QualityVerdict::Warning,
                        0.3 + 0.2 * strength,
                        format!(
                            "{described} inside a {label}, though some passages reach {}: the \
                             encoder may drop its top band in busy passages, or it was re-encoded \
                             from a lower bitrate",
                            khz(reach)
                        ),
                    );
                }
                return Outcome::new(
                    QualityVerdict::Pass,
                    0.6,
                    format!(
                        "Content reaches {} with a band edge at {}: consistent with a {label}",
                        khz(reach),
                        khz(wall.cutoff_hz)
                    ),
                );
            }
        }
        if c < expected - LOSSY_SUSPECT_MARGIN_HZ {
            let origin = if reencode_inner_step {
                likely_origin(&Wall {
                    shelf_end_hz: c,
                    ..wall
                })
            } else {
                likely_origin(&wall)
            };
            return Outcome::new(
                QualityVerdict::Suspect,
                0.6 + 0.35 * strength,
                format!(
                    "{described} inside a {label}, which normally reaches {}: typical of {origin} \
                     re-encoded at a higher bitrate",
                    khz(expected),
                ),
            );
        }
        if c < expected - LOSSY_WARNING_MARGIN_HZ {
            return Outcome::new(
                QualityVerdict::Warning,
                0.4 + 0.3 * strength,
                format!(
                    "{described} inside a {label}, which normally reaches {}: possibly \
                     re-encoded from a lower bitrate",
                    khz(expected)
                ),
            );
        }
        let shelf = if c > wall.cutoff_hz {
            format!(" with a faint shelf up to {}", khz(c))
        } else {
            String::new()
        };
        return Outcome::new(
            QualityVerdict::Pass,
            0.75,
            format!(
                "Cutoff at {}{shelf} is consistent with a {label}",
                khz(wall.cutoff_hz)
            ),
        );
    }
    match features.content_edge_hz {
        Some(edge) if edge >= expected - LOSSY_WARNING_MARGIN_HZ => Outcome::new(
            QualityVerdict::Pass,
            0.7,
            format!("Content reaches {}, consistent with a {label}", khz(edge)),
        ),
        Some(edge)
            if edge >= SCAN_MIN_HZ
                && edge < expected - LOSSY_SUSPECT_MARGIN_HZ
                && features.reference_db >= MIN_PROGRAM_DB =>
        {
            if grid.is_pre_rolled_off(edge) {
                return Outcome::inconclusive(format!(
                    "High frequencies roll off steeply before {} inside a {label}: consistent \
                     with a low-passed or dark master rather than a lower-bitrate re-encode",
                    khz(edge)
                ));
            }
            Outcome::new(
                QualityVerdict::Warning,
                0.35,
                format!(
                    "Content stops at {} inside a {label}, which normally reaches {}: possibly \
                     re-encoded from a lower bitrate, or a dull master",
                    khz(edge),
                    khz(expected)
                ),
            )
        }
        _ => no_wall_inconclusive(features),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A summary whose mean spectrum follows `level(hz)` and whose peak-hold
    /// sits 10 dB over it.
    fn summary(level: impl Fn(f32) -> f32) -> Summary {
        let sample_rate = 44_100;
        let bin_hz = 22_050.0 / 1024.0;
        let band_hz = 250.0;
        let mean_db = (0..=1024).map(|b| level(b as f32 * bin_hz)).collect();
        let hold_db = (0..(22_050.0 / band_hz) as usize)
            .map(|b| level((b as f32 + 0.5) * band_hz) + 10.0)
            .collect();
        Summary {
            sample_rate,
            bin_hz,
            mean_db,
            band_hz,
            hold_db,
            active_seconds: 60.0,
        }
    }

    fn wall_of(level: impl Fn(f32) -> f32) -> Wall {
        Grid::new(&summary(level))
            .find_wall(SCAN_MIN_HZ)
            .expect("a wall")
    }

    #[test]
    fn single_step_wall_is_placed_halfway_down() {
        let wall = wall_of(|f| if f < 16_000.0 { 10.0 } else { -60.0 });
        assert!((wall.cutoff_hz - 16_000.0).abs() <= 100.0, "{wall:?}");
    }

    #[test]
    fn two_step_edge_is_placed_at_the_sharp_step() {
        // Measured on a 128 kbps source re-encoded at 320 kbps: music to
        // 15.5 kHz, a faint sfb21 shelf to 16.6 kHz, then the floor.
        let wall = wall_of(|f| match f {
            f if f < 15_500.0 => 13.0,
            f if f < 16_600.0 => -18.0,
            _ => -65.0,
        });
        assert!((wall.cutoff_hz - 15_500.0).abs() <= 100.0, "{wall:?}");
        assert!(wall.shelf_end_hz >= 16_500.0, "{wall:?}");
        assert_eq!(wall.kind, WallKind::Hard);
    }

    #[test]
    fn wide_two_step_shelf_is_placed_at_the_sharp_step() {
        // Music to 15.0 kHz, a 1.6 kHz faint shelf to 16.6 kHz (30 dB under
        // music), then a 36 dB drop to the floor. `find_wall` merges both
        // steps and lands at 16.6 kHz; `step_above_shelf` moves the cutoff
        // back to 15.0 kHz.
        let wall = wall_of(|f| match f {
            f if f < 15_000.0 => -55.0,
            f if f < 16_600.0 => -85.0,
            _ => -121.0,
        });
        assert!((wall.cutoff_hz - 15_000.0).abs() <= 100.0, "{wall:?}");
        assert!((wall.shelf_end_hz - 16_600.0).abs() <= 100.0, "{wall:?}");
        assert_eq!(wall.kind, WallKind::Hard);
    }

    #[test]
    fn faint_shelf_with_ripple_is_still_placed_at_the_sharp_step() {
        // Shelf sits only 8 dB over the floor and has a small 3 dB bump in
        // the middle.
        let wall = wall_of(|f| match f {
            f if f < 15_000.0 => -55.0,
            f if (15_700.0..15_900.0).contains(&f) => -89.0,
            f if f < 16_600.0 => -92.0,
            _ => -100.0,
        });
        assert!((wall.cutoff_hz - 15_000.0).abs() <= 100.0, "{wall:?}");
        assert_eq!(wall.kind, WallKind::Hard);
    }

    #[test]
    fn dip_that_returns_to_music_before_wall_keeps_the_wall() {
        // A notch around 15.0 kHz followed by real treble returning to music
        // level at 15.7-16.6 kHz is not a shelf.
        let wall = wall_of(|f| match f {
            f if f < 15_000.0 => 10.0,
            f if f < 15_600.0 => -10.0,
            f if f < 16_600.0 => 8.0,
            _ => -60.0,
        });
        assert!((wall.cutoff_hz - 16_600.0).abs() <= 100.0, "{wall:?}");
    }

    #[test]
    fn shelf_near_20_khz_is_a_transition_band() {
        let wall = wall_of(|f| match f {
            f if f < 19_400.0 => 10.0,
            f if f < 20_400.0 => -15.0,
            _ => -70.0,
        });
        assert!(wall.cutoff_hz >= 20_200.0, "{wall:?}");
    }

    fn opus_edge_of(level: impl Fn(f32) -> f32) -> Option<OpusEdge> {
        Grid::new(&summary(level)).opus_edge()
    }

    #[test]
    fn opus_step_at_20_khz_onto_a_flat_floor_is_found() {
        // Music sloping gently down to 20 kHz, then Opus leakage 20 dB under it.
        let edge = opus_edge_of(|f| {
            if f < 20_000.0 {
                10.0 - f / 4000.0
            } else {
                -15.0
            }
        })
        .expect("an Opus edge");
        assert!((edge.edge_hz - 20_000.0).abs() <= 100.0, "{edge:?}");
        assert!((15.0..25.0).contains(&edge.step_db), "{edge:?}");
    }

    #[test]
    fn mastering_low_pass_near_20_khz_is_not_opus() {
        // A gentle low-pass keeps sloping down past the edge.
        assert!(
            opus_edge_of(|f| if f < 20_000.0 {
                5.0
            } else {
                -12.0 - (f - 20_000.0) / 400.0
            })
            .is_none()
        );
        // A steep one falls to the noise floor, far below Opus leakage.
        assert!(opus_edge_of(|f| if f < 20_000.0 { 5.0 } else { -60.0 }).is_none());
        // One at another frequency isn't Opus's fixed band edge.
        assert!(opus_edge_of(|f| if f < 20_600.0 { 5.0 } else { -15.0 }).is_none());
        // Full-band treble has no step at all.
        assert!(opus_edge_of(|f| 10.0 - f / 2000.0).is_none());
    }

    #[test]
    fn gentle_fade_into_a_wall_keeps_the_wall() {
        // Treble rolling off 10 dB per kilohertz before a 17 kHz cut is not
        // a shelf: there is no step at its top.
        let wall = wall_of(|f| match f {
            f if f < 14_000.0 => 10.0,
            f if f < 17_000.0 => 10.0 - (f - 14_000.0) / 100.0,
            _ => -70.0,
        });
        assert!(wall.cutoff_hz >= 16_800.0, "{wall:?}");
    }

    #[test]
    fn steep_fade_into_a_wall_keeps_the_wall() {
        // Steep, but no steeper at one point than the next: not a step.
        for slope_db_per_khz in [20.0, 24.0, 26.0, 28.0, 30.0, 35.0] {
            for wall_hz in [16_000.0, 17_000.0, 18_000.0, 19_000.0] {
                let fade_hz = wall_hz - 2500.0;
                let wall = wall_of(|f| match f {
                    f if f < fade_hz => 10.0,
                    f if f < wall_hz => 10.0 - (f - fade_hz) * slope_db_per_khz / 1000.0,
                    _ => -110.0,
                });
                assert!(
                    (wall.cutoff_hz - wall_hz).abs() <= 100.0,
                    "{slope_db_per_khz} dB/kHz into {wall_hz} Hz: {wall:?}"
                );
            }
        }
    }

    #[test]
    fn second_drop_inside_a_shelf_is_not_the_cutoff() {
        // The shelf falls again on its way up, by more than the first step.
        for (step, second, end) in [
            (15_500.0, 16_000.0, 16_700.0),
            (15_600.0, 16_100.0, 16_800.0),
        ] {
            let wall = wall_of(|f| match f {
                f if f < step => 10.0,
                f if f < second => -6.0,
                f if f < end => -27.0,
                _ => -75.0,
            });
            assert!((wall.cutoff_hz - step).abs() <= 100.0, "{wall:?}");
        }
    }

    fn judged_two_step(
        format: AudioFormat,
        bitrate_kbps: Option<u32>,
        [step_hz, end_hz]: [f32; 2],
        shelf_db: f32,
    ) -> Judgement {
        judge(
            &summary(|f| match f {
                f if f < step_hz => 0.0,
                f if f < end_hz => shelf_db,
                _ => -70.0,
            }),
            &Context {
                format,
                sample_rate: 44_100,
                bitrate_kbps,
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: None,
            },
        )
    }

    #[test]
    fn mp3_whose_shelf_reaches_its_bitrates_low_pass_passes() {
        // LAME at 160 kbps and V4: a step at 16.0 kHz, then a shelf up to the
        // encoder's low-pass at 17.3 kHz.
        let genuine = judged_two_step(AudioFormat::Mp3, Some(160), [16_000.0, 17_300.0], -25.0);
        assert_eq!(genuine.verdict, QualityVerdict::Pass, "{genuine:?}");
        assert!(
            genuine
                .reason
                .contains("16.0 kHz with a faint shelf up to 17.3 kHz")
        );
        let cutoff = genuine.cutoff_hz.expect("a cutoff");
        assert!((cutoff - 16_000.0).abs() <= 100.0, "{genuine:?}");
        // A 128 kbps source's shelf ends too low for any of these bitrates.
        let from_128 = [15_000.0, 16_600.0];
        for kbps in [160, 192, 320] {
            let upscaled = judged_two_step(AudioFormat::Mp3, Some(kbps), from_128, -30.0);
            assert_eq!(upscaled.verdict, QualityVerdict::Suspect, "{upscaled:?}");
            assert!(upscaled.reason.contains("128 kbps"), "{upscaled:?}");
        }
    }

    #[test]
    fn lossless_two_step_edge_is_judged_by_its_low_pass() {
        // A step just under 15 kHz is still a 128 kbps source's edge.
        for step in [14_900.0, 15_000.0, 15_500.0] {
            let judged = judged_two_step(AudioFormat::Flac, None, [step, 16_600.0], -30.0);
            assert_eq!(judged.verdict, QualityVerdict::Suspect, "{judged:?}");
            assert!(judged.reason.contains("128 kbps MP3"), "{judged:?}");
        }
        // A step at 16 kHz doesn't make a higher low-pass a 128 kbps one.
        for (end, origin) in [(17_400.0, "160 kbps"), (18_400.0, "192 kbps")] {
            let judged = judged_two_step(AudioFormat::Wav, None, [16_000.0, end], -16.0);
            assert!(judged.reason.contains("16.0 kHz"), "{judged:?}");
            assert!(judged.reason.contains(origin), "{judged:?}");
        }
        // Nor does it make a less steep wall there Suspect.
        let sloped = judge(
            &summary(|f| match f {
                f if f < 16_000.0 => 0.0,
                f if f < 17_650.0 => -15.0,
                f if f < 18_950.0 => -15.0 - (f - 17_650.0) * 40.0 / 1300.0,
                _ => -57.0,
            }),
            &Context {
                format: AudioFormat::Wav,
                sample_rate: 44_100,
                bitrate_kbps: None,
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: None,
            },
        );
        assert_eq!(sloped.verdict, QualityVerdict::Warning, "{sloped:?}");
    }

    #[test]
    fn a_low_wall_in_a_high_bitrate_opus_or_vorbis_file_is_suspect() {
        let judged = |format, kbps, wall_hz: f32| {
            judge(
                &summary(|f| if f < wall_hz { 10.0 } else { -60.0 }),
                &Context {
                    format,
                    sample_rate: 44_100,
                    bitrate_kbps: Some(kbps),
                    frame_grid: FrameGridCheck::NotRun,
                    lame_lowpass_hz: None,
                },
            )
            .verdict
        };
        for (format, kbps) in [(AudioFormat::Opus, 160), (AudioFormat::Vorbis, 192)] {
            assert_eq!(judged(format, kbps, 16_000.0), QualityVerdict::Suspect);
            assert_eq!(judged(format, kbps, 20_000.0), QualityVerdict::Pass);
        }
        // Where the encoder itself stops this low, it says nothing.
        assert_eq!(
            judged(AudioFormat::Vorbis, 112, 17_200.0),
            QualityVerdict::Pass
        );
        assert_eq!(
            judged(AudioFormat::Opus, 64, 16_000.0),
            QualityVerdict::Pass
        );
    }

    /// Builds a synthetic summary at an arbitrary sample rate with explicit
    /// mean and peak-hold functions.
    fn summary_at(
        sample_rate: u32,
        mean: impl Fn(f32) -> f32,
        hold: impl Fn(f32) -> f32,
    ) -> Summary {
        let nyquist = sample_rate as f32 / 2.0;
        let bins = if sample_rate > 48_000 { 2048 } else { 1024 };
        let bin_hz = nyquist / bins as f32;
        let band_hz = 250.0;
        let mean_db = (0..=bins).map(|b| mean(b as f32 * bin_hz)).collect();
        let hold_db = (0..(nyquist / band_hz) as usize)
            .map(|b| hold((b as f32 + 0.5) * band_hz))
            .collect();
        Summary {
            sample_rate,
            bin_hz,
            mean_db,
            band_hz,
            hold_db,
            active_seconds: 60.0,
        }
    }

    #[test]
    fn hires_upsample_onto_empty_and_flat_splatter_floors_is_suspect() {
        let ctx = Context {
            format: AudioFormat::Flac,
            sample_rate: 96_000,
            bitrate_kbps: None,
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: None,
        };
        // CD audio upsampled to 96 kHz with an empty ultrasonic band.
        let empty = summary_at(
            96_000,
            |f| if f < 21_500.0 { -55.0 } else { -122.0 },
            |f| if f < 21_500.0 { -45.0 } else { -120.0 },
        );
        let res_empty = judge(&empty, &ctx);
        assert_eq!(res_empty.verdict, QualityVerdict::Suspect, "{res_empty:?}");
        assert!(res_empty.reason.contains("upsampled"), "{res_empty:?}");

        // Loud/clipped CD audio upsampled to 96 kHz leaving dead-flat white
        // clipping splatter (-88 dB mean, -78 dB peak-hold) across 22-48 kHz.
        let splatter = summary_at(
            96_000,
            |f| if f < 21_800.0 { -55.0 } else { -88.0 },
            |f| if f < 21_800.0 { -45.0 } else { -78.0 },
        );
        let res_splatter = judge(&splatter, &ctx);
        assert_eq!(
            res_splatter.verdict,
            QualityVerdict::Suspect,
            "{res_splatter:?}"
        );
        assert!(
            res_splatter.reason.contains("upsampled"),
            "{res_splatter:?}"
        );

        // 20 kHz MP3 upsampled to 96 kHz onto flat splatter with sporadic peaks.
        let mp3_up96 = summary_at(
            96_000,
            |f| if f < 19_900.0 { -55.0 } else { -90.0 },
            |f| if f < 19_900.0 { -45.0 } else { -76.0 },
        );
        let res_mp3 = judge(&mp3_up96, &ctx);
        assert_eq!(res_mp3.verdict, QualityVerdict::Suspect, "{res_mp3:?}");
    }

    #[test]
    fn hires_downsampled_frame_grid_is_suspect() {
        let s = summary_at(
            96_000,
            |f| if f < 21_500.0 { -55.0 } else { -88.0 },
            |f| if f < 21_500.0 { -45.0 } else { -78.0 },
        );
        let res = judge(
            &s,
            &Context {
                format: AudioFormat::Flac,
                sample_rate: 96_000,
                bitrate_kbps: None,
                frame_grid: FrameGridCheck::Searched {
                    segments: 12,
                    strongest: Some(FrameGrid {
                        codec: LossyCodec::Mp3,
                        phase: 120,
                        hits: 9,
                        hit_times_sec: vec![5.0, 10.0, 15.0],
                        zero_share: 0.45,
                        control_share: 0.12,
                        resampled_to_hz: Some(44_100),
                    }),
                },
                lame_lowpass_hz: None,
            },
        );
        assert_eq!(res.verdict, QualityVerdict::Suspect, "{res:?}");
        assert!(
            res.reason.contains("44.1 kHz") && res.reason.contains("resampled to 96 kHz"),
            "{res:?}"
        );
    }

    #[test]
    fn genuine_hires_masters_pass() {
        type Curve = fn(f32) -> f32;
        let ctx = Context {
            format: AudioFormat::Flac,
            sample_rate: 96_000,
            bitrate_kbps: None,
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: None,
        };
        let cases: [(&str, Curve); 6] = [
            ("wideband pink", |f| {
                -45.0 - 3.0 * (f.max(1000.0) / 1000.0).log2()
            }),
            ("warm -12 dB/oct above 12 kHz", |f| {
                if f <= 12_000.0 {
                    -50.0
                } else {
                    -50.0 - 12.0 * (f / 12_000.0).log2()
                }
            }),
            ("steep -24 dB/oct analog above 15 kHz", |f| {
                if f <= 15_000.0 {
                    -50.0
                } else {
                    (-50.0 - 24.0 * (f / 15_000.0).log2()).max(-105.0)
                }
            }),
            ("vinyl rip with -90 dB hiss and 30 kHz resonance", |f| {
                let base = if f <= 10_000.0 {
                    -50.0
                } else {
                    (-50.0 - 18.0 * (f / 10_000.0).log2()).max(-90.0)
                };
                let bump = 10.0 * (-((f - 30_000.0) / 3500.0).powi(2)).exp();
                base + bump
            }),
            ("soft 24 kHz mastering filter", |f| {
                if f <= 24_000.0 {
                    -55.0
                } else {
                    -55.0 - 18.0 * (f / 24_000.0).log2()
                }
            }),
            ("30 kHz band-limited hi-res master", |f| {
                if f <= 30_000.0 {
                    -55.0 - 4.0 * (f.max(1000.0) / 1000.0).log2()
                } else {
                    -108.0
                }
            }),
        ];
        for (name, mean) in cases {
            let s = summary_at(96_000, mean, |f| mean(f) + 12.0);
            let res = judge(&s, &ctx);
            assert_eq!(res.verdict, QualityVerdict::Pass, "{name}: {res:?}");
        }
    }

    #[test]
    fn lossy_cross_codec_and_dual_window_frame_grids_are_suspect() {
        let full = summary(|f| -50.0 - f / 4000.0);
        let grid = |codec| FrameGridCheck::Searched {
            segments: 12,
            strongest: Some(FrameGrid {
                codec,
                phase: 64,
                hits: 10,
                hit_times_sec: vec![5.0, 10.0, 15.0],
                zero_share: 0.42,
                control_share: 0.14,
                resampled_to_hz: None,
            }),
        };
        let aac_in_mp3 = judge(
            &full,
            &Context {
                format: AudioFormat::Mp3,
                sample_rate: 44_100,
                bitrate_kbps: Some(320),
                frame_grid: grid(LossyCodec::Aac),
                lame_lowpass_hz: Some(20_500),
            },
        );
        assert_eq!(aac_in_mp3.verdict, QualityVerdict::Suspect);
        assert!(
            aac_in_mp3.reason.contains("AAC frame grid")
                && aac_in_mp3.reason.contains("re-encoded from an AAC"),
            "{aac_in_mp3:?}"
        );

        let mp3_in_aac = judge(
            &full,
            &Context {
                format: AudioFormat::Aac,
                sample_rate: 44_100,
                bitrate_kbps: Some(256),
                frame_grid: grid(LossyCodec::Mp3),
                lame_lowpass_hz: None,
            },
        );
        assert_eq!(mp3_in_aac.verdict, QualityVerdict::Suspect);
        assert!(mp3_in_aac.reason.contains("MP3 frame grid"));

        let dual_aac = judge(
            &full,
            &Context {
                format: AudioFormat::Aac,
                sample_rate: 44_100,
                bitrate_kbps: Some(256),
                frame_grid: grid(LossyCodec::Aac),
                lame_lowpass_hz: None,
            },
        );
        assert_eq!(dual_aac.verdict, QualityVerdict::Suspect);
        assert!(dual_aac.reason.contains("Both sine and KBD AAC"));
    }

    #[test]
    fn lossy_opus_edge_in_48khz_aac_and_mp3_is_flagged() {
        let opus_18db = summary_at(
            48_000,
            |f| if f < 20_000.0 { -50.0 } else { -68.0 },
            |f| if f < 20_000.0 { -40.0 } else { -62.0 },
        );
        for (format, kbps) in [(AudioFormat::Aac, 256), (AudioFormat::Mp3, 256)] {
            let res = judge(
                &opus_18db,
                &Context {
                    format,
                    sample_rate: 48_000,
                    bitrate_kbps: Some(kbps),
                    frame_grid: FrameGridCheck::NotRun,
                    lame_lowpass_hz: None,
                },
            );
            assert_eq!(res.verdict, QualityVerdict::Suspect, "{format:?}: {res:?}");
            assert!(res.reason.contains("re-encoded from Opus"), "{res:?}");
        }
        // Moderate step (13.5 dB) stays Warning.
        let opus_13db = summary_at(
            48_000,
            |f| if f < 20_000.0 { -50.0 } else { -63.5 },
            |f| if f < 20_000.0 { -40.0 } else { -58.0 },
        );
        let warn = judge(
            &opus_13db,
            &Context {
                format: AudioFormat::Aac,
                sample_rate: 48_000,
                bitrate_kbps: Some(256),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: None,
            },
        );
        assert_eq!(warn.verdict, QualityVerdict::Warning, "{warn:?}");

        // Honest 48 kHz 320 kbps MP3 drops > 40 dB at 20.5 kHz, so not Opus.
        let honest_320 = summary_at(
            48_000,
            |f| if f < 20_500.0 { -50.0 } else { -115.0 },
            |f| if f < 20_500.0 { -40.0 } else { -110.0 },
        );
        let pass = judge(
            &honest_320,
            &Context {
                format: AudioFormat::Mp3,
                sample_rate: 48_000,
                bitrate_kbps: Some(320),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: Some(20_500),
            },
        );
        assert_eq!(pass.verdict, QualityVerdict::Pass, "{pass:?}");
    }

    #[test]
    fn lossy_reencode_two_step_shelf_above_17khz_is_flagged() {
        // 192 kbps MP3 re-encoded at 320 kbps: 16 dB inner step at 18.4 kHz
        // onto a flat shelf (-68 dB) up to the 320 kbps outer wall at 20.4 kHz
        // (-115 dB). `find_wall` lands on 20.4 kHz and
        // `reencode_step_above_shelf` pulls the cutoff back to 18.4 kHz.
        let s = summary(|f| match f {
            f if f < 18_400.0 => -52.0,
            f if f < 20_400.0 => -68.0,
            _ => -115.0,
        });
        let res = judge(
            &s,
            &Context {
                format: AudioFormat::Mp3,
                sample_rate: 44_100,
                bitrate_kbps: Some(320),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: Some(20_500),
            },
        );
        assert!(
            matches!(
                res.verdict,
                QualityVerdict::Warning | QualityVerdict::Suspect
            ),
            "{res:?}"
        );
        let cutoff = res.cutoff_hz.expect("cutoff");
        assert!((cutoff - 18_400.0).abs() <= 150.0, "{res:?}");
        let wall = res.features.wall.expect("wall");
        assert!(
            (wall.drop_db - 16.0).abs() <= 2.0,
            "inner step drop should be ~16 dB, not outer wall: {wall:?}"
        );
    }

    #[test]
    fn lame_lowpass_raises_expected_cutoff_for_v0_and_never_lowers_it() {
        // 18.6 kHz wall inside a 256 kbps MP3: without a LAME header, expected
        // is 18.8 kHz (within warning margin -> Pass). With a V0 LAME header
        // declaring 22.1 kHz, expected rises to 19.6 kHz -> Warning.
        let s = summary(|f| if f < 18_600.0 { -50.0 } else { -115.0 });
        let without = judge(
            &s,
            &Context {
                format: AudioFormat::Mp3,
                sample_rate: 44_100,
                bitrate_kbps: Some(256),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: None,
            },
        );
        assert_eq!(without.verdict, QualityVerdict::Pass, "{without:?}");
        let with_v0 = judge(
            &s,
            &Context {
                format: AudioFormat::Mp3,
                sample_rate: 44_100,
                bitrate_kbps: Some(256),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: Some(22_100),
            },
        );
        assert_eq!(with_v0.verdict, QualityVerdict::Warning, "{with_v0:?}");

        // A 320 kbps MP3 declaring a 15.6 kHz LAME lowpass (such as a 32 kHz
        // re-encode of a 96 kbps MP3) must NOT lower expected below 19.5 kHz.
        let s_low = summary(|f| if f < 15_000.0 { -50.0 } else { -115.0 });
        let still_suspect = judge(
            &s_low,
            &Context {
                format: AudioFormat::Mp3,
                sample_rate: 44_100,
                bitrate_kbps: Some(320),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: Some(15_600),
            },
        );
        assert_eq!(
            still_suspect.verdict,
            QualityVerdict::Suspect,
            "{still_suspect:?}"
        );
    }

    #[test]
    fn lossy_flat_splatter_floor_does_not_suppress_wall() {
        // 17.8 kHz hard wall inside a V0 MP3 (expected 19.6 kHz) onto a
        // dead-flat -92 dB clipping-splatter floor whose peak-hold sits 16 dB
        // above it (-76 dB). The flat splatter must not downgrade Suspect.
        let s = summary_at(
            44_100,
            |f| if f < 17_800.0 { -50.0 } else { -92.0 },
            |f| if f < 17_800.0 { -40.0 } else { -76.0 },
        );
        let res = judge(
            &s,
            &Context {
                format: AudioFormat::Mp3,
                sample_rate: 44_100,
                bitrate_kbps: Some(256),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: Some(22_100),
            },
        );
        assert_eq!(res.verdict, QualityVerdict::Suspect, "{res:?}");
    }

    #[test]
    fn pre_rolled_off_dark_mp3_is_inconclusive_while_real_128k_upscale_stays_suspect() {
        // Honest 320 kbps MP3 of material low-passed at 12 kHz (rolls off at
        // ~60 dB/oct to -85 dB at 16 kHz before LAME's ATH cuts the tail).
        let dark = summary(|f| {
            if f <= 12_000.0 {
                -45.0
            } else if f < 16_500.0 {
                -45.0 - 85.0 * (f / 12_000.0).log2()
            } else {
                -120.0
            }
        });
        for kbps in [256, 320] {
            let res = judge(
                &dark,
                &Context {
                    format: AudioFormat::Mp3,
                    sample_rate: 44_100,
                    bitrate_kbps: Some(kbps),
                    frame_grid: FrameGridCheck::NotRun,
                    lame_lowpass_hz: Some(20_500),
                },
            );
            assert_eq!(res.verdict, QualityVerdict::Inconclusive, "{kbps}: {res:?}");
        }

        // Real 128 -> 320 kbps MP3 stays bright up to 15.8 kHz and then drops.
        let fake = summary(|f| if f < 15_800.0 { -50.0 } else { -120.0 });
        let res = judge(
            &fake,
            &Context {
                format: AudioFormat::Mp3,
                sample_rate: 44_100,
                bitrate_kbps: Some(320),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: Some(20_500),
            },
        );
        assert_eq!(res.verdict, QualityVerdict::Suspect, "{res:?}");
    }

    #[test]
    fn hires_88_2_and_192_khz_upsamples_and_genuine_masters_are_judged_and_skip_opus_edge() {
        for rate in [88_200, 192_000] {
            let ctx = Context {
                format: AudioFormat::Flac,
                sample_rate: rate,
                bitrate_kbps: None,
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: None,
            };
            // CD-rate audio upsampled onto flat ultrasonic splatter with a
            // 20 kHz step: must be Suspect and must NOT expose opus_edge.
            let upsampled = summary_at(
                rate,
                |f| if f < 20_000.0 { -55.0 } else { -80.0 },
                |f| if f < 20_000.0 { -45.0 } else { -70.0 },
            );
            let res_up = judge(&upsampled, &ctx);
            assert_eq!(
                res_up.verdict,
                QualityVerdict::Suspect,
                "{rate}: {res_up:?}"
            );
            assert!(
                res_up.features.opus_edge.is_none(),
                "hi-res {rate} Hz must not populate opus_edge: {res_up:?}"
            );

            // Genuine hi-res master with real ultrasonic rolloff passes.
            let genuine = summary_at(
                rate,
                |f| -48.0 - 4.0 * (f.max(1000.0) / 1000.0).log2(),
                |f| -36.0 - 4.0 * (f.max(1000.0) / 1000.0).log2(),
            );
            let res_ok = judge(&genuine, &ctx);
            assert_eq!(res_ok.verdict, QualityVerdict::Pass, "{rate}: {res_ok:?}");
            assert!(res_ok.features.opus_edge.is_none());
        }
    }
}
