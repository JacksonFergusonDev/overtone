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
// | LOSSY_SUSPECT_MARGIN_HZ     | 1500 Hz    | Wall this far under the bitrate's expected cutoff: upscaled |
// | LOSSY_WARNING_MARGIN_HZ     | 700 Hz     | Wall this far under it: Warning                             |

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
/// A lossy file whose wall sits this far under its bitrate's expected
/// cutoff is Suspect of being re-encoded from a lower bitrate.
pub const LOSSY_SUSPECT_MARGIN_HZ: f32 = 1500.0;
pub const LOSSY_WARNING_MARGIN_HZ: f32 = 700.0;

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

/// Expected frequency ceiling for a container/bitrate, paired with a short
/// human-readable label for spectrogram overlays.
pub(crate) fn expected_ceiling(
    format: AudioFormat,
    sample_rate: u32,
    bitrate_kbps: Option<u32>,
) -> Option<(f32, String)> {
    match format {
        AudioFormat::Mp3 | AudioFormat::Aac | AudioFormat::Opus | AudioFormat::Vorbis => {
            let kbps = bitrate_kbps?;
            let hz = expected_lossy_cutoff_hz(format, kbps)?;
            let codec = container_name(format);
            Some((hz, format!("{kbps} kbps {codec}")))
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
        opus_edge: grid.opus_edge(),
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
    } else if matches!(
        context.format,
        AudioFormat::Mp3 | AudioFormat::Aac | AudioFormat::Opus | AudioFormat::Vorbis
    ) {
        judge_lossy(&features, context)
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
    if let Some(wall) = features.wall.filter(|w| {
        w.kind == WallKind::Hard
            && w.cutoff_hz <= HIRES_CONTENT_MIN_HZ
            && w.sporadic_content_to_hz.is_none()
    }) {
        let mut reason = format!(
            "{} and nothing above it inside a {container}: upsampled from CD-rate audio",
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
    if grid.has_content_above(HIRES_CONTENT_MIN_HZ) {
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

fn judge_lossy(features: &SpectralFeatures, context: &Context) -> Outcome {
    let codec = container_name(context.format);
    let Some(kbps) = context.bitrate_kbps else {
        return Outcome::inconclusive(format!(
            "{codec} bitrate unknown, so there's nothing to compare the cutoff with"
        ));
    };
    let label = format!("{kbps} kbps {codec}");
    let Some(expected) = expected_lossy_cutoff_hz(context.format, kbps) else {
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
    if let Some(wall) = features.wall {
        // A step at 16 kHz and a shelf up to the low-pass this bitrate uses
        // is an ordinary encode in one pass: only the low-pass counts then.
        let c = if wall.shelf_end_hz >= expected {
            wall.shelf_end_hz
        } else {
            wall.cutoff_hz
        };
        let strength = wall_strength(&wall);
        let described = describe_wall(&wall);
        if let Some(reach) = wall.sporadic_content_to_hz {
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
        if c < expected - LOSSY_SUSPECT_MARGIN_HZ {
            return Outcome::new(
                QualityVerdict::Suspect,
                0.6 + 0.35 * strength,
                format!(
                    "{described} inside a {label}, which normally reaches {}: typical of {} \
                     re-encoded at a higher bitrate",
                    khz(expected),
                    likely_origin(&wall)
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
}
