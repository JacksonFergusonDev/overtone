//! Calibrated thresholds and codec cutoff/ceiling tables for spectral verdicts.

use overtone_model::AudioFormat;

use super::explain::container_name;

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
pub(super) const HIRES_ULTRA_MIN_SPAN_HZ: f32 = 4_000.0;
pub(super) const HIRES_EMPTY_MEAN_DB: f32 = -120.0;
pub(super) const HIRES_EMPTY_HOLD_P95_DB: f32 = -100.0;
pub(super) const HIRES_FLAT_MAX_SPREAD_DB: f32 = 3.0;
pub(super) const HIRES_FLAT_MAX_TILT_DB: f32 = 4.0;
pub(super) const HIRES_FLAT_MAX_PEAK_OVER_MEAN_DB: f32 = 20.0;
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
pub(super) const REENCODE_MIN_BITRATE_KBPS: u32 = 224;
pub(super) const REENCODE_OUTER_MIN_HZ: f32 = 19_000.0;
pub(super) const REENCODE_SHELF_MIN_HZ: f32 = 700.0;
pub(super) const REENCODE_SHELF_MAX_HZ: f32 = 3_000.0;
pub(super) const REENCODE_STEP_MAX_HZ: f32 = 19_200.0;
pub(super) const REENCODE_SHELF_BELOW_DB: f32 = 14.0;
pub(super) const REENCODE_SHELF_PEAK_BELOW_DB: f32 = 10.0;
pub(super) const REENCODE_SHELF_OVER_FLOOR_DB: f32 = 8.0;
pub(super) const REENCODE_SHELF_MAX_SPREAD_DB: f32 = 4.0;
/// Opus 20 kHz step preserved inside a high-bitrate 48 kHz MP3 or AAC file.
pub(super) const OPUS_LOSSY_MIN_STEP_DB: f32 = 12.0;
pub(super) const OPUS_LOSSY_TOLERANCE_HZ: f32 = 200.0;
pub(super) const OPUS_LOSSY_SHARPNESS: f32 = 0.72;
pub(super) const OPUS_LOSSY_AAC_FLOOR_HI_HZ: f32 = 20_950.0;
pub(super) const OPUS_LOSSY_MP3_FLOOR_HI_HZ: f32 = 22_500.0;
pub(super) const OPUS_LOSSY_DEEP_STEP_DB: f32 = 25.0;
pub(super) const OPUS_LOSSY_DEEP_MAX_SPREAD_DB: f32 = 3.5;
/// Pre-wall roll-off thresholds protecting genuinely low-passed / dark
/// material encoded honestly at high bitrates (where the outer encoder drops
/// an already-quiet tail near 16 to 19 kHz).
pub(super) const ROLLOFF_BELOW_MAX_DB: f32 = -76.0;
pub(super) const ROLLOFF_REF_DROP_DB: f32 = 28.0;
pub(super) const ROLLOFF_MID_DROP_DB: f32 = 20.0;
pub(super) const ROLLOFF_SLOPE_MIN_DB_PER_OCT: f32 = 38.0;
pub(super) const ROLLOFF_DEEP_BELOW_MAX_DB: f32 = -95.0;
pub(super) const ROLLOFF_DEEP_REF_DROP_DB: f32 = 22.0;
pub(super) const ROLLOFF_DEEP_MID_DROP_DB: f32 = 18.0;
pub(super) const ROLLOFF_DEEP_SLOPE_MIN_DB_PER_OCT: f32 = 28.0;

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
pub(super) const TOP_GUARD_HZ: f32 = 150.0;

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
