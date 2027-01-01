//! Quality verdict decision policy for lossless, hi-res, and lossy tracks.

use overtone_model::{AudioFormat, QualityVerdict};

use super::super::frame_grid::{FrameGrid, FrameGridCheck, LossyCodec};
use super::super::spectrum::{FLOOR_DB, Summary};
use super::explain::{container_name, describe_wall, khz, khz_exact, likely_origin};
use super::grid::{Grid, std_dev};
use super::thresholds::{
    CONTENT_MIN_DB, FLAT_FLOOR_MIN_SPAN_HZ, GRID_HZ, HARD_STEEPNESS_DB_PER_OCT,
    HIRES_CONTENT_MIN_HZ, HIRES_MIN_RATE_HZ, HIRES_UPSAMPLE_SUSPECT_DROP_DB,
    HIRES_UPSAMPLE_WARNING_DROP_DB, HOLD_GAP_MIN_DB, LOSSY_SUSPECT_MARGIN_HZ,
    LOSSY_WARNING_MARGIN_HZ, MIN_ACTIVE_SECONDS, MIN_PROGRAM_DB, OPUS_MIN_STEP_DB, PASS_MIN_HZ,
    REENCODE_MIN_BITRATE_KBPS, REENCODE_OUTER_MIN_HZ, SCAN_MIN_HZ, SPORADIC_CONTENT_MARGIN_HZ,
    SUSPECT_MAX_HZ, SUSPECT_MIN_HZ, SUSPECT_STEEP_MAX_HZ, VERY_STEEP_DB_PER_OCT, WALL_MIN_DROP_DB,
    effective_lossy_cutoff_hz,
};
use super::{SpectralFeatures, Wall, WallKind};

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
