//! Quick Double planner: tempo octave folding, drop & Serato cue anchor
//! resolution, vocal-clash detection, drop loudness leveling, and two-deck
//! session assembly.
//!
//! Pure alignment and compatibility functions take model structs directly so
//! unit tests run without audio hardware or real DJ libraries.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use overtone_audio::double::{
    CANONICAL_SAMPLE_RATE, DecodedWindow, DoubleDeckAudio, DoubleSession, TARGET_DROP_LUFS,
    VOCAL_ACTIVE_THRESHOLD, db_to_linear, decode_deck_window, evaluate_transition,
    measure_window_lufs, micro_align_offset_ms, stretch_window, transition_window_bars,
    trim_db_for_lufs,
};
use overtone_model::{
    BeatStructure, DeckSide, DoubleAnchor, DoubleAnchorKind, DoubleCompatibility,
    DoubleDeckSummary, DoubleLiveControls, DoublePlan, DoublePrepareRequest,
    DoubleTransitionConfig, GridReview, Instrument, KeyBpm, MusicMap, MusicalKey, SectionKind,
    TimeRange, TrackId, activity_level, loudness_lufs,
};

use crate::CoreError;

/// Default pre-roll length before the drop (`16` bars).
pub const DEFAULT_PRE_ROLL_BARS: u32 = 16;
/// Default audition length after the drop (`32` bars).
pub const DEFAULT_POST_DROP_BARS: u32 = 32;
/// Bars heard before a window that reaches further back than the pre-roll.
const AUDITION_LEAD_BARS: u32 = 4;
/// Bars after a window that reaches past the post-drop length, for echo and
/// reverb tails.
const AUDITION_TAIL_BARS: u32 = 8;
/// Extra bars decoded on each side of Deck B so live `±1` / `±4` / `±8` bar
/// phrase shifts play real audio from memory without re-decoding.
pub const DECK_B_MARGIN_BARS: u32 = 8;
/// Stretch threshold (`6%`) above which the compatibility strip warns.
pub const STRETCH_WARNING_PCT: f32 = 6.0;
/// `MusicMap` curve sampling step in frames at `48 kHz` (`0.1 s` = `4,800` frames).
pub const CURVE_STEP_FRAMES: usize = 4_800;

/// Track metadata and analysis inputs needed to plan one deck of Quick Double.
#[derive(Debug, Clone)]
pub struct DeckInput {
    pub track_id: TrackId,
    pub path: PathBuf,
    pub duration_sec: f32,
    pub key_bpm: KeyBpm,
    pub structure: BeatStructure,
    pub music_map: Option<MusicMap>,
    /// Beat This! couldn't run, so beats and sections come from Overtone's
    /// simple estimator.
    pub beats_estimated: bool,
    pub integrated_lufs: Option<f32>,
    pub anchors: Vec<DoubleAnchor>,
}

/// Cached decoded window for Deck A so cycling candidate Deck Bs skips re-decoding Deck A.
#[derive(Debug, Clone)]
pub struct CachedDeckWindow {
    pub track_id: TrackId,
    pub anchor_id: String,
    pub pre_roll_bars: u32,
    pub post_drop_bars: u32,
    pub bar_sec_bits: u32,
    pub anchor_sec_bits: u32,
    pub window: DecodedWindow,
}

/// Folds `bpm_b` into `bpm_a`'s tempo octave (`1.0x`, `2.0x`, or `0.5x`),
/// returning `(folded_bpm_b, octave_factor, stretch_pct)`.
///
/// Half-time (`0.5x`) and double-time (`2.0x`) folding only apply when the folded
/// tempo actually lands within `20%` of `bpm_a` and closer than `1.0x`, so unrelated
/// tempos (such as 128 BPM house vs. 175 BPM DnB) do not fold to 256 BPM and slow down.
pub fn fold_tempo(bpm_a: f32, bpm_b: f32) -> (f32, f32, f32) {
    if !bpm_a.is_finite() || !bpm_b.is_finite() || bpm_a <= 0.0 || bpm_b <= 0.0 {
        let fallback = if bpm_b.is_finite() && bpm_b > 0.0 {
            bpm_b
        } else {
            120.0
        };
        return (fallback, 1.0, 0.0);
    }
    let mut best_factor = 1.0_f32;
    let mut best_abs_pct = ((bpm_a / bpm_b - 1.0) * 100.0).abs();
    for factor in [2.0_f32, 0.5] {
        let folded = bpm_b * factor;
        let abs_pct = ((bpm_a / folded - 1.0) * 100.0).abs();
        if abs_pct <= 20.0 && abs_pct < best_abs_pct {
            best_abs_pct = abs_pct;
            best_factor = factor;
        }
    }
    let folded_b = bpm_b * best_factor;
    let stretch_pct = (bpm_a / folded_b - 1.0) * 100.0;
    (folded_b, best_factor, stretch_pct)
}

/// Effective BPM for a deck: prefers a valid fused/model `BeatStructure.bpm` when
/// aligned with `KeyBpm.bpm`, or unfolds `BeatStructure.bpm` / falls back to `KeyBpm.bpm`.
pub fn effective_deck_bpm(key_bpm: &KeyBpm, structure: &BeatStructure) -> f32 {
    #[allow(clippy::cast_possible_truncation)]
    let tag_bpm = key_bpm
        .bpm
        .map(|b| b as f32)
        .filter(|&b| b.is_finite() && b > 30.0 && b < 300.0);
    let grid_bpm = (structure.bpm.is_finite() && structure.bpm > 30.0 && structure.bpm < 300.0)
        .then_some(structure.bpm);

    match (tag_bpm, grid_bpm) {
        (Some(tag), Some(grid)) => {
            // If tag BPM and grid BPM agree within 3% (same octave), prefer the fused grid's
            // exact mean-interval BPM; if tag BPM put it in a specific DJ octave (e.g. 174 vs 87),
            // fold grid BPM to the DJ's chosen tag octave when within 3%.
            for factor in [1.0_f32, 2.0, 0.5] {
                let candidate = grid * factor;
                if ((candidate - tag) / tag).abs() <= 0.03 {
                    return candidate;
                }
            }
            grid
        }
        (None, Some(grid)) => grid,
        (Some(tag), None) => tag,
        (None, None) => 128.0,
    }
}

/// Parses a `MusicalKey` from `KeyBpm`, if present.
pub fn parsed_key(key_bpm: &KeyBpm) -> Option<MusicalKey> {
    let display = key_bpm.key.as_ref()?;
    display
        .camelot
        .as_deref()
        .and_then(MusicalKey::parse)
        .or_else(|| MusicalKey::parse(&display.raw))
}

/// Snaps `sec` to the nearest downbeat within half a bar (`0.5 * bar_sec`).
pub fn snap_to_downbeat(sec: f32, downbeats: &[f32], bar_sec: f32) -> f32 {
    let max_dist = (0.55 * bar_sec).max(0.25);
    downbeats
        .iter()
        .copied()
        .min_by(|a, b| (a - sec).abs().total_cmp(&(b - sec).abs()))
        .filter(|&d| (d - sec).abs() <= max_dist)
        .unwrap_or(sec)
}

/// Resolves all drop, section, and Serato hot-cue anchors for a track.
pub fn resolve_anchors(path: &Path, structure: &BeatStructure, bpm: f32) -> Vec<DoubleAnchor> {
    let bar_sec = 4.0 * 60.0 / bpm.max(40.0);
    let mut anchors = Vec::new();

    // 1. Detected `SectionKind::Drop` sections.
    let mut drop_index = 0_u32;
    for section in &structure.sections {
        if section.kind == SectionKind::Drop {
            drop_index += 1;
            let snapped = snap_to_downbeat(section.start_sec, &structure.downbeats, bar_sec);
            anchors.push(DoubleAnchor {
                id: format!("drop-{drop_index}"),
                label: format!("Drop {drop_index}"),
                kind: DoubleAnchorKind::Drop,
                position_sec: section.start_sec,
                snapped_sec: snapped,
                color: None,
            });
        }
    }

    // 2. Fallback structural sections when no explicit Drop was labeled.
    if anchors.is_empty() {
        let mut candidates: Vec<_> = structure
            .sections
            .iter()
            .filter(|s| !matches!(s.kind, SectionKind::Intro | SectionKind::Outro))
            .collect();
        candidates.sort_by(|a, b| b.energy.total_cmp(&a.energy));
        candidates.truncate(2);
        candidates.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        for (idx, section) in candidates.into_iter().enumerate() {
            let num = idx + 1;
            let snapped = snap_to_downbeat(section.start_sec, &structure.downbeats, bar_sec);
            anchors.push(DoubleAnchor {
                id: format!("section-{num}"),
                label: format!("Section {num}"),
                kind: DoubleAnchorKind::Section,
                position_sec: section.start_sec,
                snapped_sec: snapped,
                color: None,
            });
        }
    }

    // 3. On-demand Serato hot cues, in builds that include DJ software sync.
    #[cfg(feature = "dj-sync")]
    anchors.extend(serato_cue_anchors(path, structure, bar_sec));
    #[cfg(not(feature = "dj-sync"))]
    let _ = path;

    // 4. Downbeat grid fallback if the file had neither sections nor cues.
    if anchors.is_empty() {
        let default_sec = structure
            .downbeats
            .get(16)
            .or_else(|| structure.downbeats.first())
            .copied()
            .unwrap_or((structure.duration_sec * 0.25).max(0.0));
        anchors.push(DoubleAnchor {
            id: "downbeat-1".to_owned(),
            label: if structure.downbeats.len() > 16 {
                "Bar 17".to_owned()
            } else {
                "Bar 1".to_owned()
            },
            kind: DoubleAnchorKind::Downbeat,
            position_sec: default_sec,
            snapped_sec: default_sec,
            color: None,
        });
    }

    anchors
}

/// Reads a track's Serato hot cues (`Markers2`, falling back to legacy `Markers_`).
#[cfg(feature = "dj-sync")]
fn serato_cue_anchors(path: &Path, structure: &BeatStructure, bar_sec: f32) -> Vec<DoubleAnchor> {
    let mut anchors = Vec::new();
    if let Ok(serato) = overtone_sync_serato::tags::read_serato_tags(path) {
        if let Some(m2) = serato.markers2.as_ref().filter(|m| !m.cues.is_empty()) {
            let mut cues = m2.cues.clone();
            cues.sort_by_key(|c| c.index);
            for cue in cues {
                #[allow(clippy::cast_precision_loss)]
                let pos = cue.position_ms as f32 / 1000.0;
                let snapped = snap_to_downbeat(pos, &structure.downbeats, bar_sec);
                let slot = u16::from(cue.index) + 1;
                let trimmed = cue.name.trim();
                let label = if trimmed.is_empty() {
                    format!("Cue {slot}")
                } else {
                    format!("Cue {slot}: {trimmed}")
                };
                anchors.push(DoubleAnchor {
                    id: format!("cue-{slot}"),
                    label,
                    kind: DoubleAnchorKind::SeratoCue,
                    position_sec: pos,
                    snapped_sec: snapped,
                    color: Some(cue.color.to_string()),
                });
            }
        } else if let Some(legacy) = serato.legacy_markers.as_ref() {
            let mut cues = legacy.cues.clone();
            cues.sort_by_key(|c| c.index);
            for cue in cues {
                #[allow(clippy::cast_precision_loss)]
                let pos = cue.position_ms as f32 / 1000.0;
                let snapped = snap_to_downbeat(pos, &structure.downbeats, bar_sec);
                let slot = u16::from(cue.index) + 1;
                anchors.push(DoubleAnchor {
                    id: format!("cue-{slot}"),
                    label: format!("Cue {slot}"),
                    kind: DoubleAnchorKind::SeratoCue,
                    position_sec: pos,
                    snapped_sec: snapped,
                    color: Some(cue.color.to_string()),
                });
            }
        }
    }
    anchors
}

/// Picks the requested anchor by `id`, which can be a free point, falling back
/// to the first `Drop` or first anchor.
pub fn select_anchor(
    anchors: &[DoubleAnchor],
    requested_id: Option<&str>,
    downbeats: &[f32],
    duration_sec: f32,
    bpm: f32,
) -> Option<DoubleAnchor> {
    if let Some(id) = requested_id {
        if let Some(found) = anchors.iter().find(|a| a.id == id) {
            return Some(found.clone());
        }
        if let Some(point) = free_point(id, downbeats, duration_sec, bpm) {
            return Some(point);
        }
    }
    anchors
        .iter()
        .find(|a| a.kind == DoubleAnchorKind::Drop)
        .or_else(|| anchors.first())
        .cloned()
}

/// The anchor an `at:<ms>` id names, kept inside the track and left off the
/// grid exactly as chosen.
fn free_point(id: &str, downbeats: &[f32], duration_sec: f32, bpm: f32) -> Option<DoubleAnchor> {
    let ms: u64 = id.strip_prefix("at:")?.parse().ok()?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ms = ms.min((f64::from(duration_sec.max(0.0)) * 1000.0) as u64);
    #[allow(clippy::cast_precision_loss)]
    let sec = ms as f32 / 1000.0;
    Some(DoubleAnchor {
        id: format!("at:{ms}"),
        label: point_label(sec, downbeats, 4.0 * 60.0 / bpm.max(40.0)),
        kind: DoubleAnchorKind::Free,
        position_sec: sec,
        snapped_sec: sec,
        color: None,
    })
}

/// "Bar 33", "Bar 33.3" on the third beat, or a time where there is no grid.
fn point_label(sec: f32, downbeats: &[f32], bar_sec: f32) -> String {
    let after = downbeats.partition_point(|&downbeat| downbeat <= sec + bar_sec / 8.0);
    let Some(index) = after.checked_sub(1) else {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let whole = sec.max(0.0) as u32;
        return format!("{}:{:02}", whole / 60, whole % 60);
    };
    let length = downbeats
        .get(index + 1)
        .map_or(bar_sec, |next| next - downbeats[index]);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let beats = ((sec - downbeats[index]) * 4.0 / length.max(0.1))
        .round()
        .max(0.0) as usize;
    let bar = index + 1 + beats / 4;
    match beats % 4 {
        0 => format!("Bar {bar}"),
        beat => format!("Bar {bar}.{}", beat + 1),
    }
}

/// Estimates a deck's drop loudness (in LUFS), preferring `MusicMap.loudness` over the
/// drop section, then measured BS.1770-4 loudness of the decoded drop slice, then the
/// track's overall `LoudnessReport.integrated_lufs`.
pub fn resolve_drop_lufs(
    map: Option<&MusicMap>,
    anchor_sec: f32,
    bar_sec: f32,
    decoded_drop_slice: &[f32],
    sample_rate: u32,
    fallback_integrated_lufs: Option<f32>,
) -> f32 {
    if let Some(map) = map
        && !map.loudness.is_empty()
    {
        let end_sec = (anchor_sec + 16.0 * bar_sec).min(map.duration_sec);
        if end_sec > anchor_sec + 1.0
            && let (Some(from), Some(to)) = (
                map.curve_index(anchor_sec, map.loudness.len()),
                map.curve_index(end_sec - 1e-3, map.loudness.len()),
            )
        {
            let slice = &map.loudness[from..=to.max(from)];
            if !slice.is_empty() {
                #[allow(clippy::cast_precision_loss)]
                let mean_lufs =
                    slice.iter().map(|&b| loudness_lufs(b)).sum::<f32>() / slice.len() as f32;
                if mean_lufs.is_finite() && mean_lufs > -55.0 {
                    return mean_lufs;
                }
            }
        }
    }

    if let Some(measured) = measure_window_lufs(decoded_drop_slice, sample_rate) {
        return measured;
    }

    fallback_integrated_lufs
        .filter(|l| l.is_finite() && *l > -55.0)
        .unwrap_or(TARGET_DROP_LUFS)
}

/// The loudness a deck is leveled by. A free point can sit in a quiet
/// breakdown, which would boost the whole deck, so it is leveled by the drop
/// instead of by what follows the point. Without a loudness curve the drop's
/// first bars are decoded and measured, as they are when the drop is the point.
fn deck_lufs(
    input: &DeckInput,
    anchor: &DoubleAnchor,
    bar_sec: f32,
    following: &[f32],
) -> Result<f32, CoreError> {
    let drop = (anchor.kind == DoubleAnchorKind::Free)
        .then(|| {
            input
                .anchors
                .iter()
                .find(|known| known.kind == DoubleAnchorKind::Drop)
        })
        .flatten();
    let at = drop.unwrap_or(anchor).snapped_sec;
    let mapped = input
        .music_map
        .as_ref()
        .is_some_and(|map| !map.loudness.is_empty());
    let measured;
    let following = if anchor.kind != DoubleAnchorKind::Free {
        following
    } else if drop.is_some() && !mapped {
        measured = decode_deck_window(
            &input.path,
            f64::from(at),
            0.0,
            8.0 * f64::from(bar_sec),
            CANONICAL_SAMPLE_RATE,
        )?;
        &measured.samples[measured.anchor_frame * 2..]
    } else {
        &[]
    };
    Ok(resolve_drop_lufs(
        input.music_map.as_ref(),
        at,
        bar_sec,
        following,
        CANONICAL_SAMPLE_RATE,
        input.integrated_lufs,
    ))
}

/// Samples a `MusicMap`'s `Instrument::Vocal` curve at `step_frames` steps aligned
/// to a deck buffer where `anchor_frame` corresponds to `anchor_sec` and 1 second of
/// buffer audio advances `tempo_scale` seconds in the original file.
pub fn build_deck_vocal_curve(
    map: Option<&MusicMap>,
    total_frames: usize,
    anchor_frame: usize,
    sample_rate: u32,
    anchor_sec: f32,
    tempo_scale: f64,
    step_frames: usize,
) -> Vec<f32> {
    let Some(map) = map else {
        return Vec::new();
    };
    let Some(lane) = map.lane(Instrument::Vocal) else {
        return Vec::new();
    };
    if lane.activity.is_empty() || total_frames == 0 || step_frames == 0 {
        return Vec::new();
    }

    let steps = total_frames.div_ceil(step_frames);
    let sr = f64::from(sample_rate.max(1));
    let mut curve = Vec::with_capacity(steps);

    for step in 0..steps {
        let mid_frame = (step * step_frames + step_frames / 2).min(total_frames.saturating_sub(1));
        let dt_buf_sec = (mid_frame as f64 - anchor_frame as f64) / sr;
        #[allow(clippy::cast_possible_truncation)]
        let orig_sec = anchor_sec + (dt_buf_sec * tempo_scale) as f32;
        if orig_sec < 0.0 || orig_sec > map.duration_sec {
            curve.push(0.0);
        } else if let Some(idx) = map.curve_index(orig_sec, lane.activity.len()) {
            curve.push(activity_level(lane.activity[idx]));
        } else {
            curve.push(0.0);
        }
    }
    curve
}

/// Detects timeline intervals where both decks are audible together and both have
/// `vocal > VOCAL_ACTIVE_THRESHOLD` (`0.30`).
#[allow(clippy::too_many_arguments)]
pub fn detect_vocal_clashes(
    vocal_a: &[f32],
    anchor_a_frame: usize,
    vocal_b: &[f32],
    anchor_b_frame: usize,
    timeline_frames: usize,
    drop_frame: usize,
    bar_frames: usize,
    step_frames: usize,
    sample_rate: u32,
    transition: DoubleTransitionConfig,
    bar_offset_b: i32,
    nudge_ms: f32,
) -> (Vec<TimeRange>, u32) {
    if vocal_a.is_empty()
        || vocal_b.is_empty()
        || timeline_frames == 0
        || step_frames == 0
        || sample_rate == 0
    {
        return (Vec::new(), 0);
    }

    let sr_f32 = sample_rate as f32;
    let bar_sec = (bar_frames.max(1) as f32) / sr_f32;
    #[allow(clippy::cast_possible_truncation)]
    let shift_b = (bar_offset_b as isize)
        .saturating_mul(isize::try_from(bar_frames).unwrap_or(0))
        .saturating_add((f64::from(nudge_ms) / 1000.0 * f64::from(sample_rate)).round() as isize);

    let steps = timeline_frames.div_ceil(step_frames);
    let step_sec = step_frames as f32 / sr_f32;
    let mut raw_spans: Vec<TimeRange> = Vec::new();

    for step in 0..steps {
        let frame = step * step_frames;
        let rel = isize::try_from(frame).unwrap_or(0) - isize::try_from(drop_frame).unwrap_or(0);
        #[allow(clippy::cast_precision_loss)]
        let bar_rel = rel as f32 / bar_frames.max(1) as f32;
        let target = evaluate_transition(transition, bar_rel, bar_sec, DeckSide::A, None, 0.0, 0.0);
        if target.deck_a.fader <= 0.15 || target.deck_b.fader <= 0.15 {
            continue;
        }
        let idx_a = isize::try_from(anchor_a_frame)
            .unwrap_or(0)
            .saturating_add(rel);
        let idx_b = isize::try_from(anchor_b_frame)
            .unwrap_or(0)
            .saturating_add(rel)
            .saturating_sub(shift_b);
        if idx_a < 0 || idx_b < 0 {
            continue;
        }
        let va = vocal_a
            .get(idx_a.unsigned_abs() / step_frames)
            .copied()
            .unwrap_or(0.0);
        let vb = vocal_b
            .get(idx_b.unsigned_abs() / step_frames)
            .copied()
            .unwrap_or(0.0);

        if va > VOCAL_ACTIVE_THRESHOLD && vb > VOCAL_ACTIVE_THRESHOLD {
            let start = step as f32 * step_sec;
            let end = ((step + 1) as f32 * step_sec).min(timeline_frames as f32 / sr_f32);
            // Merge across short (< 0.35 s) syllable gaps.
            if let Some(last) = raw_spans.last_mut()
                && start - last.end_sec <= 0.35
            {
                last.end_sec = end;
            } else {
                raw_spans.push(TimeRange {
                    start_sec: start,
                    end_sec: end,
                });
            }
        }
    }

    // Keep spans lasting at least 0.5 s so single transient vocal chops don't trigger noise.
    let spans: Vec<TimeRange> = raw_spans
        .into_iter()
        .filter(|s| s.end_sec - s.start_sec >= 0.5)
        .collect();

    let bar_sec = (bar_frames.max(1) as f32) / sr_f32;
    let total_clash_sec: f32 = spans.iter().map(|s| s.end_sec - s.start_sec).sum();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clash_bars = if total_clash_sec <= 0.0 || bar_sec <= 0.0 {
        0
    } else {
        (total_clash_sec / bar_sec).ceil() as u32
    };

    (spans, clash_bars)
}

/// Evaluates tempo, harmonic, grid, and vocal-clash compatibility for two tracks.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_compatibility(
    bpm_a: Option<f32>,
    bpm_b: Option<f32>,
    key_bpm_a: &KeyBpm,
    key_bpm_b: &KeyBpm,
    grid_review_a: Option<GridReview>,
    grid_review_b: Option<GridReview>,
    variable_tempo_a: bool,
    variable_tempo_b: bool,
    vocal_clash_spans: Vec<TimeRange>,
    vocal_clash_bars: u32,
) -> DoubleCompatibility {
    let (folded_bpm_b, octave_factor, stretch_pct) = match (bpm_a, bpm_b) {
        (Some(a), Some(b)) => {
            let (folded, oct, pct) = fold_tempo(a, b);
            (Some(folded), oct, pct)
        }
        _ => (bpm_b, 1.0, 0.0),
    };
    let stretch_warning = stretch_pct.abs() > STRETCH_WARNING_PCT;

    let key_a = parsed_key(key_bpm_a);
    let key_b = parsed_key(key_bpm_b);
    let (harmonic, same_key) = match (key_a, key_b) {
        (Some(ka), Some(kb)) => (Some(ka.is_camelot_adjacent(kb)), ka == kb),
        _ => (None, false),
    };

    #[allow(clippy::cast_possible_truncation)]
    let tempo_score = (55.0 - stretch_pct.abs() * 5.0).round().clamp(0.0, 55.0) as i32;
    let key_score = match (harmonic, same_key) {
        (Some(true), true) => 35,
        (Some(true), false) => 28,
        (None, _) => 12,
        (Some(false), _) => 0,
    };
    let vocal_bonus = if vocal_clash_bars == 0 {
        10
    } else {
        -(i32::try_from(vocal_clash_bars.min(5)).unwrap_or(5) * 4)
    };
    let stability_penalty = i32::from(
        grid_review_a.is_some() || grid_review_b.is_some() || variable_tempo_a || variable_tempo_b,
    ) * 8;
    let score = (tempo_score + key_score + vocal_bonus - stability_penalty).clamp(0, 100);

    DoubleCompatibility {
        bpm_a,
        bpm_b,
        folded_bpm_b,
        octave_factor,
        stretch_pct,
        stretch_warning,
        harmonic,
        same_key,
        camelot_a: key_a.map(MusicalKey::camelot),
        camelot_b: key_b.map(MusicalKey::camelot),
        vocal_clash_bars,
        vocal_clash_spans,
        grid_review_a,
        grid_review_b,
        variable_tempo_a,
        variable_tempo_b,
        score,
    }
}

struct TimelinePlan {
    pre_roll_bars: u32,
    post_drop_bars: u32,
    bpm_a: f32,
    bpm_b_raw: f32,
    folded_bpm_b: f32,
    octave_factor: f32,
    stretch_pct: f32,
    tempo_ratio: f64,
    anchor_a: DoubleAnchor,
    anchor_b: DoubleAnchor,
    bar_a_sec: f32,
    bar_b_sec: f32,
    bar_frames: usize,
}

struct PreparedDeckAudio {
    deck_a_cache: CachedDeckWindow,
    stretched_b: Vec<f32>,
    anchor_b_frame: usize,
    auto_micro_offset_ms: f32,
    nudge_ms: f32,
    bar_offset_b: i32,
    drop_lufs_a: f32,
    drop_lufs_b: f32,
    trim_db_a: f32,
    trim_db_b: f32,
}

struct ScoredDouble {
    vocal_a: Vec<f32>,
    vocal_b: Vec<f32>,
    compatibility: DoubleCompatibility,
}

/// Bars to decode before and after the lined-up point: what was asked for, or
/// more when the transition window reaches further.
fn audition_bars(pre_roll: u32, post_drop: u32, transition: DoubleTransitionConfig) -> (u32, u32) {
    let transition = transition.sanitized();
    let (start, end) = transition_window_bars(
        transition.anchor,
        transition.duration_bars,
        transition.offset_bars,
    );
    let longer = |asked: u32, reach: f32, spare: u32| {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let needed = reach.max(0.0).ceil() as u32;
        if needed > asked {
            needed + spare
        } else {
            asked
        }
    };
    (
        longer(pre_roll.clamp(4, 32), -start, AUDITION_LEAD_BARS),
        longer(post_drop.clamp(8, 64), end, AUDITION_TAIL_BARS),
    )
}

fn plan_double_timeline(
    input_a: &DeckInput,
    input_b: &DeckInput,
    request: &DoublePrepareRequest,
) -> Result<TimelinePlan, CoreError> {
    let (pre_roll_bars, post_drop_bars) = audition_bars(
        request.pre_roll_bars,
        request.post_drop_bars,
        request.transition,
    );

    let bpm_a = effective_deck_bpm(&input_a.key_bpm, &input_a.structure);
    let bpm_b_raw = effective_deck_bpm(&input_b.key_bpm, &input_b.structure);
    let (folded_bpm_b, octave_factor, stretch_pct) = fold_tempo(bpm_a, bpm_b_raw);
    let tempo_ratio = (f64::from(bpm_a) / f64::from(folded_bpm_b.max(30.0))).clamp(
        overtone_audio::double::stretch::MIN_TEMPO_RATIO,
        overtone_audio::double::stretch::MAX_TEMPO_RATIO,
    );

    let anchor_a = select_anchor(
        &input_a.anchors,
        request.anchor_a_id.as_deref(),
        &input_a.structure.downbeats,
        input_a.duration_sec,
        bpm_a,
    )
    .ok_or_else(|| {
        CoreError::Audio(overtone_audio::AudioError::Io {
            path: input_a.path.clone(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Deck A has no drop or beat anchors",
            ),
        })
    })?;
    let anchor_b = select_anchor(
        &input_b.anchors,
        request.anchor_b_id.as_deref(),
        &input_b.structure.downbeats,
        input_b.duration_sec,
        bpm_b_raw,
    )
    .ok_or_else(|| {
        CoreError::Audio(overtone_audio::AudioError::Io {
            path: input_b.path.clone(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Deck B has no drop or beat anchors",
            ),
        })
    })?;

    let bar_a_sec = 4.0 * 60.0 / bpm_a;
    let bar_b_sec = 4.0 * 60.0 / folded_bpm_b;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let bar_frames = (f64::from(bar_a_sec) * f64::from(CANONICAL_SAMPLE_RATE)).round() as usize;

    Ok(TimelinePlan {
        pre_roll_bars,
        post_drop_bars,
        bpm_a,
        bpm_b_raw,
        folded_bpm_b,
        octave_factor,
        stretch_pct,
        tempo_ratio,
        anchor_a,
        anchor_b,
        bar_a_sec,
        bar_b_sec,
        bar_frames,
    })
}

fn prepare_deck_audio(
    input_a: &DeckInput,
    input_b: &DeckInput,
    timeline: &TimelinePlan,
    request: &DoublePrepareRequest,
    cached_a: Option<&CachedDeckWindow>,
) -> Result<PreparedDeckAudio, CoreError> {
    let anchor_a_sec = timeline.anchor_a.snapped_sec;
    let anchor_b_sec = timeline.anchor_b.snapped_sec;

    let pre_a_sec = f64::from(timeline.pre_roll_bars) * f64::from(timeline.bar_a_sec);
    let post_a_sec = f64::from(timeline.post_drop_bars) * f64::from(timeline.bar_a_sec);

    // Reuse cached Deck A window if track, anchor, bar duration, anchor time, and bar lengths match.
    let bar_sec_bits = timeline.bar_a_sec.to_bits();
    let anchor_sec_bits = anchor_a_sec.to_bits();
    let deck_a_cache = if let Some(c) = cached_a
        && c.track_id == input_a.track_id
        && c.anchor_id == timeline.anchor_a.id
        && c.pre_roll_bars == timeline.pre_roll_bars
        && c.post_drop_bars == timeline.post_drop_bars
        && c.bar_sec_bits == bar_sec_bits
        && c.anchor_sec_bits == anchor_sec_bits
    {
        c.clone()
    } else {
        let win = decode_deck_window(
            &input_a.path,
            f64::from(anchor_a_sec),
            pre_a_sec,
            post_a_sec,
            CANONICAL_SAMPLE_RATE,
        )?;
        CachedDeckWindow {
            track_id: input_a.track_id,
            anchor_id: timeline.anchor_a.id.clone(),
            pre_roll_bars: timeline.pre_roll_bars,
            post_drop_bars: timeline.post_drop_bars,
            bar_sec_bits,
            anchor_sec_bits,
            window: win,
        }
    };
    let win_a = &deck_a_cache.window;

    // Decode Deck B with margin bars on both sides so live bar shifts never run out of audio.
    let pre_b_bars = timeline.pre_roll_bars + DECK_B_MARGIN_BARS;
    let post_b_bars = timeline.post_drop_bars + DECK_B_MARGIN_BARS;
    let raw_win_b = decode_deck_window(
        &input_b.path,
        f64::from(anchor_b_sec),
        f64::from(pre_b_bars) * f64::from(timeline.bar_b_sec),
        f64::from(post_b_bars) * f64::from(timeline.bar_b_sec),
        CANONICAL_SAMPLE_RATE,
    )?;

    let stretched_b = stretch_window(
        &raw_win_b.samples,
        CANONICAL_SAMPLE_RATE,
        timeline.tempo_ratio,
        request.stretch_mode,
    );
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let anchor_b_frame = ((raw_win_b.anchor_frame as f64) / timeline.tempo_ratio)
        .round()
        .clamp(0.0, (stretched_b.len() / 2) as f64) as usize;

    // 8-bar post-drop slices for kick micro-alignment and loudness measurement.
    let align_frames = (8 * timeline.bar_frames).max(CANONICAL_SAMPLE_RATE as usize * 2);

    let slice_a_end = (win_a.anchor_frame + align_frames).min(win_a.total_frames());
    let drop_slice_a = if win_a.anchor_frame < slice_a_end {
        &win_a.samples[win_a.anchor_frame * 2..slice_a_end * 2]
    } else {
        &[]
    };
    let total_b_frames = stretched_b.len() / 2;
    let slice_b_end = (anchor_b_frame + align_frames).min(total_b_frames);
    let drop_slice_b = if anchor_b_frame < slice_b_end {
        &stretched_b[anchor_b_frame * 2..slice_b_end * 2]
    } else {
        &[]
    };

    let auto_micro_offset_ms =
        micro_align_offset_ms(drop_slice_a, drop_slice_b, CANONICAL_SAMPLE_RATE);
    let sanitized_controls = DoubleLiveControls {
        transition: request.transition,
        bass_owner: request.bass_owner,
        solo: None,
        nudge_ms: request.nudge_ms.unwrap_or(auto_micro_offset_ms),
        bar_offset_b: request.bar_offset_b,
    }
    .sanitized();
    let nudge_ms = sanitized_controls.nudge_ms;
    let bar_offset_b = sanitized_controls.bar_offset_b.clamp(-16, 16);

    let drop_lufs_a = deck_lufs(
        input_a,
        &timeline.anchor_a,
        timeline.bar_a_sec,
        drop_slice_a,
    )?;
    let drop_lufs_b = deck_lufs(
        input_b,
        &timeline.anchor_b,
        timeline.bar_b_sec,
        drop_slice_b,
    )?;
    let trim_db_a = trim_db_for_lufs(drop_lufs_a);
    let trim_db_b = trim_db_for_lufs(drop_lufs_b);

    Ok(PreparedDeckAudio {
        deck_a_cache,
        stretched_b,
        anchor_b_frame,
        auto_micro_offset_ms,
        nudge_ms,
        bar_offset_b,
        drop_lufs_a,
        drop_lufs_b,
        trim_db_a,
        trim_db_b,
    })
}

fn score_double_session(
    input_a: &DeckInput,
    input_b: &DeckInput,
    timeline: &TimelinePlan,
    audio: &PreparedDeckAudio,
    transition: DoubleTransitionConfig,
) -> ScoredDouble {
    let win_a = &audio.deck_a_cache.window;
    let total_b_frames = audio.stretched_b.len() / 2;

    let vocal_a = build_deck_vocal_curve(
        input_a.music_map.as_ref(),
        win_a.total_frames(),
        win_a.anchor_frame,
        CANONICAL_SAMPLE_RATE,
        timeline.anchor_a.snapped_sec,
        1.0,
        CURVE_STEP_FRAMES,
    );
    let vocal_b = build_deck_vocal_curve(
        input_b.music_map.as_ref(),
        total_b_frames,
        audio.anchor_b_frame,
        CANONICAL_SAMPLE_RATE,
        timeline.anchor_b.snapped_sec,
        timeline.tempo_ratio,
        CURVE_STEP_FRAMES,
    );

    let (vocal_clash_spans, vocal_clash_bars) = detect_vocal_clashes(
        &vocal_a,
        win_a.anchor_frame,
        &vocal_b,
        audio.anchor_b_frame,
        win_a.total_frames(),
        win_a.anchor_frame,
        timeline.bar_frames,
        CURVE_STEP_FRAMES,
        CANONICAL_SAMPLE_RATE,
        transition,
        audio.bar_offset_b,
        audio.nudge_ms,
    );

    let var_a = input_a
        .music_map
        .as_ref()
        .is_some_and(|m| m.summary().variable_tempo);
    let var_b = input_b
        .music_map
        .as_ref()
        .is_some_and(|m| m.summary().variable_tempo);
    let review_a = input_a.structure.grid_review.or(input_a.key_bpm.bpm_review);
    let review_b = input_b.structure.grid_review.or(input_b.key_bpm.bpm_review);

    let mut compatibility = evaluate_compatibility(
        Some(timeline.bpm_a),
        Some(timeline.bpm_b_raw),
        &input_a.key_bpm,
        &input_b.key_bpm,
        review_a,
        review_b,
        var_a,
        var_b,
        vocal_clash_spans,
        vocal_clash_bars,
    );
    compatibility.folded_bpm_b = Some(timeline.folded_bpm_b);
    compatibility.octave_factor = timeline.octave_factor;
    compatibility.stretch_pct = timeline.stretch_pct;

    ScoredDouble {
        vocal_a,
        vocal_b,
        compatibility,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_deck_summary(
    input: &DeckInput,
    bpm: f32,
    anchor: &DoubleAnchor,
    bar_sec: f32,
    pre_roll_bars: u32,
    post_drop_bars: u32,
    drop_lufs: f32,
    trim_db: f32,
) -> DoubleDeckSummary {
    let anchor_sec = anchor.snapped_sec;
    let mut anchors = input.anchors.clone();
    if !anchors.iter().any(|known| known.id == anchor.id) {
        anchors.push(anchor.clone());
    }
    #[allow(clippy::cast_precision_loss)]
    let window_start_sec = anchor_sec - pre_roll_bars as f32 * bar_sec;
    #[allow(clippy::cast_precision_loss)]
    let window_end_sec = anchor_sec + post_drop_bars as f32 * bar_sec;
    DoubleDeckSummary {
        track_id: input.track_id,
        bpm,
        duration_sec: input.duration_sec,
        anchors,
        selected_anchor_id: anchor.id.clone(),
        anchor_sec,
        window_start_sec,
        window_end_sec,
        bar_sec,
        drop_lufs,
        trim_db,
        has_music_map: input.music_map.is_some(),
        beats_estimated: input.beats_estimated,
        sections: input.structure.sections.clone(),
        downbeats: input.structure.downbeats.clone(),
    }
}

/// Prepares a complete [`DoublePlan`] and [`DoubleSession`] from two [`DeckInput`]s,
/// reusing `cached_a` when Deck A's track, anchor, and window bars haven't changed.
pub fn build_double_session(
    input_a: &DeckInput,
    input_b: &DeckInput,
    request: &DoublePrepareRequest,
    cached_a: Option<&CachedDeckWindow>,
) -> Result<(DoublePlan, DoubleSession, CachedDeckWindow), CoreError> {
    let timeline = plan_double_timeline(input_a, input_b, request)?;
    let audio = prepare_deck_audio(input_a, input_b, &timeline, request, cached_a)?;
    let transition = request.transition.sanitized();
    let scored = score_double_session(input_a, input_b, &timeline, &audio, transition);

    let win_a = &audio.deck_a_cache.window;
    #[allow(clippy::cast_precision_loss)]
    let drop_timeline_sec = win_a.anchor_frame as f32 / CANONICAL_SAMPLE_RATE as f32;
    #[allow(clippy::cast_precision_loss)]
    let timeline_duration_sec = win_a.total_frames() as f32 / CANONICAL_SAMPLE_RATE as f32;

    let plan = DoublePlan {
        deck_a: build_deck_summary(
            input_a,
            timeline.bpm_a,
            &timeline.anchor_a,
            timeline.bar_a_sec,
            timeline.pre_roll_bars,
            timeline.post_drop_bars,
            audio.drop_lufs_a,
            audio.trim_db_a,
        ),
        deck_b: build_deck_summary(
            input_b,
            timeline.bpm_b_raw,
            &timeline.anchor_b,
            timeline.bar_b_sec,
            timeline.pre_roll_bars,
            timeline.post_drop_bars,
            audio.drop_lufs_b,
            audio.trim_db_b,
        ),
        compatibility: scored.compatibility,
        pre_roll_bars: timeline.pre_roll_bars,
        post_drop_bars: timeline.post_drop_bars,
        bar_duration_sec: timeline.bar_a_sec,
        drop_timeline_sec,
        timeline_duration_sec,
        auto_micro_offset_ms: audio.auto_micro_offset_ms,
        nudge_ms: audio.nudge_ms,
        bar_offset_b: audio.bar_offset_b,
        transition,
        bass_owner: request.bass_owner,
        stretch_mode: request.stretch_mode,
    };

    let session = DoubleSession {
        sample_rate: CANONICAL_SAMPLE_RATE,
        timeline_frames: win_a.total_frames(),
        drop_frame: win_a.anchor_frame,
        bar_frames: timeline.bar_frames,
        curve_step_frames: CURVE_STEP_FRAMES,
        deck_a: DoubleDeckAudio {
            samples: Arc::clone(&win_a.samples),
            anchor_frame: win_a.anchor_frame,
            trim_gain: db_to_linear(audio.trim_db_a),
            vocal_curve: Arc::new(scored.vocal_a),
        },
        deck_b: DoubleDeckAudio {
            samples: Arc::new(audio.stretched_b),
            anchor_frame: audio.anchor_b_frame,
            trim_gain: db_to_linear(audio.trim_db_b),
            vocal_curve: Arc::new(scored.vocal_b),
        },
        initial_controls: DoubleLiveControls {
            transition,
            bass_owner: request.bass_owner,
            solo: None,
            nudge_ms: audio.nudge_ms,
            bar_offset_b: audio.bar_offset_b,
        },
    };

    Ok((plan, session, audio.deck_a_cache))
}

#[cfg(test)]
mod tests {
    use overtone_model::{
        DeckSide, DoubleStretchMode, InstrumentLane, KeyDisplay, TrackSection, activity_byte,
    };
    use overtone_testkit::{Fixture, Signal, write_fixture, write_samples};
    use tempfile::TempDir;

    use super::*;

    fn key_bpm(bpm: f64, key: &str) -> KeyBpm {
        KeyBpm {
            bpm: Some(bpm),
            key: Some(KeyDisplay::from_text(key)),
            ..KeyBpm::default()
        }
    }

    #[test]
    fn fold_tempo_handles_half_and_double_time_pairings() {
        // 174 BPM DnB vs 87 BPM half-time -> 2.0x factor, 0% stretch.
        let (folded, oct, pct) = fold_tempo(174.0, 87.0);
        assert!((folded - 174.0).abs() < 1e-4);
        assert!((oct - 2.0).abs() < 1e-4);
        assert!(pct.abs() < 1e-4);

        // 85 BPM hip-hop vs 172 BPM DnB -> 0.5x factor, 86.0 folded, -1.16% stretch.
        let (folded, oct, pct) = fold_tempo(85.0, 172.0);
        assert!((folded - 86.0).abs() < 1e-4);
        assert!((oct - 0.5).abs() < 1e-4);
        assert!((pct - ((85.0 / 86.0 - 1.0) * 100.0)).abs() < 1e-3);
    }

    #[test]
    fn compatibility_scores_camelot_adjacent_higher_than_key_clash() {
        let kb_8a = key_bpm(128.0, "8A");
        let kb_9a = key_bpm(130.0, "9A"); // adjacent (+1 fifth) & +1.56% tempo
        let kb_2a = key_bpm(130.0, "2A"); // tritone clash

        let good = evaluate_compatibility(
            Some(128.0),
            Some(130.0),
            &kb_8a,
            &kb_9a,
            None,
            None,
            false,
            false,
            Vec::new(),
            0,
        );
        let clash = evaluate_compatibility(
            Some(128.0),
            Some(130.0),
            &kb_8a,
            &kb_2a,
            None,
            None,
            false,
            false,
            Vec::new(),
            0,
        );

        assert_eq!(good.harmonic, Some(true));
        assert_eq!(clash.harmonic, Some(false));
        assert!(
            good.score > clash.score + 20,
            "{} vs {}",
            good.score,
            clash.score
        );
    }

    #[test]
    fn vocal_clash_detector_flags_overlapping_active_vocals_and_respects_bar_shift() {
        let sr = 48_000_u32;
        let bar_frames = sr as usize * 2; // 2.0 s per bar (120 BPM)
        let drop_frame = 8 * bar_frames; // drop at 16.0 s
        let total_frames = 24 * bar_frames; // 48.0 s total
        let steps = total_frames / CURVE_STEP_FRAMES;

        // Both decks have vocals in bars 0..4 after the drop (16.0s..24.0s -> steps 160..240).
        let mut va = vec![0.0_f32; steps];
        let mut vb = vec![0.0_f32; steps];
        for i in 160..240 {
            va[i] = 0.85;
            vb[i] = 0.75;
        }

        let (spans, bars) = detect_vocal_clashes(
            &va,
            drop_frame,
            &vb,
            drop_frame,
            total_frames,
            drop_frame,
            bar_frames,
            CURVE_STEP_FRAMES,
            sr,
            DoubleTransitionConfig {
                vocal_ducking: true,
                ..DoubleTransitionConfig::default()
            },
            0,
            0.0,
        );
        assert_eq!(spans.len(), 1);
        assert!((spans[0].start_sec - 16.0).abs() < 0.2);
        assert!((spans[0].end_sec - 24.0).abs() < 0.2);
        assert_eq!(bars, 4);

        // Shift Deck B +4 bars later -> Deck B's vocals move to 24.0s..32.0s, zero overlap!
        let (shifted_spans, shifted_bars) = detect_vocal_clashes(
            &va,
            drop_frame,
            &vb,
            drop_frame,
            total_frames,
            drop_frame,
            bar_frames,
            CURVE_STEP_FRAMES,
            sr,
            DoubleTransitionConfig {
                vocal_ducking: true,
                ..DoubleTransitionConfig::default()
            },
            4,
            0.0,
        );
        assert!(shifted_spans.is_empty());
        assert_eq!(shifted_bars, 0);
    }

    #[test]
    fn build_double_session_aligns_drops_and_reuses_cached_deck_a() {
        let dir = TempDir::new().expect("tempdir");
        let path_a = dir.path().join("a.wav");
        let path_b = dir.path().join("b.wav");
        write_fixture(&path_a, &Signal::cd(12_000.0), Fixture::Wav { bits: 16 }).expect("wav a");
        write_fixture(&path_b, &Signal::cd(10_000.0), Fixture::Wav { bits: 16 }).expect("wav b");

        let make_input = |id: i64, path: &Path, bpm: f32, key: &str| {
            let structure = BeatStructure {
                bpm,
                beats: (0..40).map(|i| i as f32 * (60.0 / bpm)).collect(),
                downbeats: (0..10).map(|i| i as f32 * (240.0 / bpm)).collect(),
                phrase_boundaries: vec![0.0, 240.0 / bpm],
                sections: vec![TrackSection {
                    start_sec: 240.0 / bpm,
                    end_sec: 960.0 / bpm,
                    kind: SectionKind::Drop,
                    energy: 0.9,
                }],
                duration_sec: 2.0,
                model_used: "test".to_owned(),
                grid_review: None,
            };
            let map = MusicMap {
                duration_sec: 2.0,
                bpm: Some(bpm),
                beats: structure.beats.clone(),
                bars: structure.downbeats.clone(),
                sections: structure.sections.clone(),
                segment_starts: Vec::new(),
                phrase_starts: Vec::new(),
                curve_start_sec: 0.0,
                curve_interval_sec: 0.1,
                instruments: vec![InstrumentLane {
                    instrument: Instrument::Vocal,
                    spans: Vec::new(),
                    activity: vec![activity_byte(0.8); 20],
                }],
                loudness: Vec::new(),
                integrated_lufs: Some(-11.0),
            };
            let anchors = resolve_anchors(path, &structure, bpm);
            DeckInput {
                track_id: TrackId(id),
                path: path.to_path_buf(),
                duration_sec: 2.0,
                key_bpm: key_bpm(f64::from(bpm), key),
                structure,
                music_map: Some(map),
                beats_estimated: false,
                integrated_lufs: Some(-11.0),
                anchors,
            }
        };

        let in_a = make_input(1, &path_a, 128.0, "8A");
        let in_b = make_input(2, &path_b, 132.0, "9A");
        let req = DoublePrepareRequest {
            track_a: TrackId(1),
            track_b: TrackId(2),
            anchor_a_id: None,
            anchor_b_id: None,
            pre_roll_bars: 4,
            post_drop_bars: 8,
            transition: DoubleTransitionConfig {
                vocal_ducking: true,
                ..DoubleTransitionConfig::default()
            },
            bass_owner: DeckSide::A,
            stretch_mode: DoubleStretchMode::MasterTempo,
            bar_offset_b: 0,
            nudge_ms: None,
            autoplay: false,
        };

        let (plan, session, cache_a) =
            build_double_session(&in_a, &in_b, &req, None).expect("session");
        assert_eq!(plan.compatibility.harmonic, Some(true));
        assert_eq!(plan.deck_a.selected_anchor_id, "drop-1");
        assert_eq!(session.drop_frame, cache_a.window.anchor_frame);

        // Free points at the very start and end of a track prepare too.
        for (a, b) in [("at:0", "at:2000"), ("at:2000", "at:0")] {
            let free = DoublePrepareRequest {
                anchor_a_id: Some(a.to_owned()),
                anchor_b_id: Some(b.to_owned()),
                transition: DoubleTransitionConfig {
                    duration_bars: 16.0,
                    ..DoubleTransitionConfig::default()
                },
                ..req.clone()
            };
            let (plan, session, _) =
                build_double_session(&in_a, &in_b, &free, None).expect("free points");
            assert_eq!(plan.deck_a.selected_anchor_id, a);
            assert!(plan.deck_a.anchors.iter().any(|anchor| anchor.id == a));
            assert_eq!(
                plan.pre_roll_bars, 20,
                "room for a window longer than asked"
            );
            assert!(session.deck_a.samples.iter().all(|s| s.is_finite()));
            assert!(session.deck_b.samples.iter().all(|s| s.is_finite()));
        }

        // Second call with cached_a succeeds without re-decoding Deck A.
        let (plan2, _, _) =
            build_double_session(&in_a, &in_b, &req, Some(&cache_a)).expect("cached session");
        assert_eq!(plan2.drop_timeline_sec, plan.drop_timeline_sec);
    }

    #[test]
    fn a_free_point_carries_its_time_and_is_named_by_its_bar() {
        let downbeats: Vec<f32> = (0..40).map(|bar| 0.5 + bar as f32 * 2.0).collect();
        let drop = DoubleAnchor {
            id: "drop-1".to_owned(),
            label: "Drop 1".to_owned(),
            kind: DoubleAnchorKind::Drop,
            position_sec: 8.5,
            snapped_sec: 8.5,
            color: None,
        };
        let anchors = [drop];
        let pick =
            |id: &str| select_anchor(&anchors, Some(id), &downbeats, 80.0, 120.0).expect("anchor");
        let point = pick("at:64500");
        assert_eq!(
            (point.id.as_str(), point.label.as_str(), point.snapped_sec),
            ("at:64500", "Bar 33", 64.5)
        );
        assert_eq!(pick("at:65500").label, "Bar 33.3");
        // Left where it was chosen, not moved onto the grid.
        assert_eq!(pick("at:64613").snapped_sec, 64.613);
        assert_eq!(pick("at:0").label, "0:00");
        assert_eq!(pick("at:999999999").id, "at:80000");
        for nonsense in [
            "at:",
            "at:-1",
            "at:1.5",
            "at:soon",
            "at:99999999999999999999",
        ] {
            assert_eq!(pick(nonsense).id, "drop-1", "{nonsense}");
        }
        let gridless = select_anchor(&anchors, Some("at:61234"), &[], 80.0, 120.0).expect("anchor");
        assert_eq!(gridless.label, "1:01");
    }

    #[test]
    fn the_audition_grows_to_hold_the_window() {
        let config = |preset| DoubleTransitionConfig::for_preset(preset);
        let usual = config(overtone_model::DoubleTransitionPreset::BreakdownBlend);
        assert_eq!(audition_bars(16, 32, usual), (16, 32));
        let long = DoubleTransitionConfig {
            duration_bars: 64.0,
            ..usual
        };
        assert_eq!(audition_bars(16, 32, long), (68, 32));
        let late = DoubleTransitionConfig {
            offset_bars: 100.0,
            ..long
        };
        assert_eq!(audition_bars(16, 32, late), (16, 72));
    }

    #[test]
    fn quick_double_golden_parity() {
        #[derive(serde::Deserialize)]
        struct DeckVector {
            fader: f32,
            low: f32,
            mid: f32,
            high: f32,
            filter: f32,
            echo_send: f32,
            reverb_send: f32,
        }

        #[derive(serde::Deserialize)]
        struct TransitionVector {
            preset: overtone_model::DoubleTransitionPreset,
            progress: f32,
            bar_rel: f32,
            bar_sec: f32,
            bass_owner: DeckSide,
            solo: Option<DeckSide>,
            a: DeckVector,
            b: DeckVector,
        }

        #[derive(serde::Deserialize)]
        struct CamelotVector {
            a: String,
            b: String,
            compatible: bool,
            same_key: bool,
        }

        #[derive(serde::Deserialize)]
        struct FoldTempoVector {
            bpm_a: f32,
            bpm_b: f32,
            folded_bpm: f32,
            octave_factor: f32,
            stretch_pct: f32,
        }

        #[derive(serde::Deserialize)]
        struct CustomVector {
            config: DoubleTransitionConfig,
            window: (f32, f32),
            bar_rel: f32,
            bar_sec: f32,
            bass_owner: DeckSide,
            a: DeckVector,
            b: DeckVector,
        }

        #[derive(serde::Deserialize)]
        struct ParityFixture {
            custom: Vec<CustomVector>,
            presets: Vec<DoubleTransitionConfig>,
            transitions: Vec<TransitionVector>,
            camelot: Vec<CamelotVector>,
            fold_tempo: Vec<FoldTempoVector>,
        }

        const EPS: f32 = 1e-5;
        let assert_close = |actual: f32, expected: f32, label: &str| {
            assert!(
                (actual - expected).abs() < EPS,
                "{label}: actual={actual} expected={expected} diff={}",
                (actual - expected).abs()
            );
        };

        let fixture: ParityFixture =
            serde_json::from_str(include_str!("../../../app/src/lib/quickDoubleParity.json"))
                .expect("parse quickDoubleParity.json");

        assert_eq!(fixture.presets.len(), 6);
        for expected in &fixture.presets {
            let actual = DoubleTransitionConfig::for_preset(expected.preset);
            assert_eq!(actual.preset, expected.preset);
            assert_eq!(actual.anchor, expected.anchor);
            assert_eq!(actual.curve, expected.curve);
            assert_eq!(actual.echo_division, expected.echo_division);
            assert_eq!(actual.vocal_ducking, expected.vocal_ducking);
            assert_close(
                actual.duration_bars,
                expected.duration_bars,
                "duration_bars",
            );
            assert_close(actual.filter_sweep, expected.filter_sweep, "filter_sweep");
            assert_close(
                actual.filter_resonance,
                expected.filter_resonance,
                "filter_resonance",
            );
            assert_close(actual.echo_wet, expected.echo_wet, "echo_wet");
            assert_close(
                actual.echo_feedback,
                expected.echo_feedback,
                "echo_feedback",
            );
            assert_close(actual.reverb_wet, expected.reverb_wet, "reverb_wet");
            assert_close(actual.reverb_decay, expected.reverb_decay, "reverb_decay");
        }

        for vec in &fixture.transitions {
            let cfg = DoubleTransitionConfig::for_preset(vec.preset);
            let actual = overtone_audio::double::transition::evaluate_transition(
                cfg,
                vec.bar_rel,
                vec.bar_sec,
                vec.bass_owner,
                vec.solo,
                0.0,
                0.0,
            );
            let tag = format!("{:?}@{}", vec.preset, vec.progress);
            assert_close(actual.deck_a.fader, vec.a.fader, &format!("{tag}.a.fader"));
            assert_close(actual.deck_a.low, vec.a.low, &format!("{tag}.a.low"));
            assert_close(actual.deck_a.mid, vec.a.mid, &format!("{tag}.a.mid"));
            assert_close(actual.deck_a.high, vec.a.high, &format!("{tag}.a.high"));
            assert_close(
                actual.deck_a.filter,
                vec.a.filter,
                &format!("{tag}.a.filter"),
            );
            assert_close(
                actual.deck_a.echo_send,
                vec.a.echo_send,
                &format!("{tag}.a.echo_send"),
            );
            assert_close(
                actual.deck_a.reverb_send,
                vec.a.reverb_send,
                &format!("{tag}.a.reverb_send"),
            );
            assert_close(actual.deck_b.fader, vec.b.fader, &format!("{tag}.b.fader"));
            assert_close(actual.deck_b.low, vec.b.low, &format!("{tag}.b.low"));
            assert_close(actual.deck_b.mid, vec.b.mid, &format!("{tag}.b.mid"));
            assert_close(actual.deck_b.high, vec.b.high, &format!("{tag}.b.high"));
            assert_close(
                actual.deck_b.filter,
                vec.b.filter,
                &format!("{tag}.b.filter"),
            );
            assert_close(
                actual.deck_b.echo_send,
                vec.b.echo_send,
                &format!("{tag}.b.echo_send"),
            );
            assert_close(
                actual.deck_b.reverb_send,
                vec.b.reverb_send,
                &format!("{tag}.b.reverb_send"),
            );
        }

        for (index, vec) in fixture.custom.iter().enumerate() {
            let config = vec.config;
            let (start, end) =
                transition_window_bars(config.anchor, config.duration_bars, config.offset_bars);
            assert_close(start, vec.window.0, &format!("custom {index} start"));
            assert_close(end, vec.window.1, &format!("custom {index} end"));
            let actual = overtone_audio::double::transition::evaluate_transition(
                config,
                vec.bar_rel,
                vec.bar_sec,
                vec.bass_owner,
                None,
                0.0,
                0.0,
            );
            for (side, deck, expected) in
                [("a", actual.deck_a, &vec.a), ("b", actual.deck_b, &vec.b)]
            {
                for (name, value, wanted) in [
                    ("fader", deck.fader, expected.fader),
                    ("low", deck.low, expected.low),
                    ("mid", deck.mid, expected.mid),
                    ("high", deck.high, expected.high),
                    ("filter", deck.filter, expected.filter),
                    ("echo_send", deck.echo_send, expected.echo_send),
                    ("reverb_send", deck.reverb_send, expected.reverb_send),
                ] {
                    assert_close(value, wanted, &format!("custom {index} {side}.{name}"));
                }
            }
        }

        for vec in &fixture.camelot {
            let key_a = overtone_model::MusicalKey::parse(&vec.a).expect("parse key a");
            let key_b = overtone_model::MusicalKey::parse(&vec.b).expect("parse key b");
            assert_eq!(
                key_a.is_camelot_adjacent(key_b),
                vec.compatible,
                "{} vs {}",
                vec.a,
                vec.b
            );
            assert_eq!(
                key_a == key_b,
                vec.same_key,
                "{} vs {} same_key",
                vec.a,
                vec.b
            );
        }

        for vec in &fixture.fold_tempo {
            let (folded, octave, stretch) = fold_tempo(vec.bpm_a, vec.bpm_b);
            let tag = format!("fold_tempo({}, {})", vec.bpm_a, vec.bpm_b);
            assert_close(folded, vec.folded_bpm, &format!("{tag}.folded_bpm"));
            assert_close(octave, vec.octave_factor, &format!("{tag}.octave_factor"));
            assert_close(stretch, vec.stretch_pct, &format!("{tag}.stretch_pct"));
        }
    }

    #[test]
    fn a_free_point_without_a_music_map_is_leveled_by_the_measured_drop() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("quiet-then-loud.wav");
        // 20 s of a quiet breakdown, then a drop 20 dB louder.
        let signal = Signal {
            seconds: 40.0,
            ..Signal::cd(12_000.0)
        };
        let mut samples = signal.samples();
        let half = samples.len() / 2;
        for sample in &mut samples[..half] {
            *sample *= 0.1;
        }
        write_samples(&path, &samples, &signal, Fixture::Wav { bits: 16 }).expect("wav");
        let bpm = 120.0;
        let structure = BeatStructure {
            bpm,
            beats: (0..80).map(|i| i as f32 * 0.5).collect(),
            downbeats: (0..20).map(|i| i as f32 * 2.0).collect(),
            phrase_boundaries: Vec::new(),
            sections: vec![TrackSection {
                start_sec: 20.0,
                end_sec: 40.0,
                kind: SectionKind::Drop,
                energy: 0.9,
            }],
            duration_sec: 40.0,
            model_used: "test".to_owned(),
            grid_review: None,
        };
        let input = |id| DeckInput {
            track_id: TrackId(id),
            path: path.clone(),
            duration_sec: 40.0,
            key_bpm: key_bpm(f64::from(bpm), "8A"),
            anchors: resolve_anchors(&path, &structure, bpm),
            structure: structure.clone(),
            music_map: None,
            beats_estimated: false,
            integrated_lufs: Some(-30.0),
        };
        let prepare = |anchor: &str| {
            let request = DoublePrepareRequest {
                track_a: TrackId(1),
                track_b: TrackId(2),
                anchor_a_id: Some(anchor.to_owned()),
                anchor_b_id: Some(anchor.to_owned()),
                pre_roll_bars: 4,
                post_drop_bars: 8,
                transition: DoubleTransitionConfig::default(),
                bass_owner: DeckSide::A,
                stretch_mode: DoubleStretchMode::MasterTempo,
                bar_offset_b: 0,
                nudge_ms: None,
                autoplay: false,
            };
            let (plan, ..) =
                build_double_session(&input(1), &input(2), &request, None).expect("session");
            (plan.deck_a.drop_lufs, plan.deck_b.drop_lufs)
        };

        let (drop_a, drop_b) = prepare("drop-1");
        let (free_a, free_b) = prepare("at:4000");
        assert!((free_a - drop_a).abs() < 0.5, "{free_a} vs {drop_a}");
        assert!((free_b - drop_b).abs() < 0.5, "{free_b} vs {drop_b}");
    }
}
