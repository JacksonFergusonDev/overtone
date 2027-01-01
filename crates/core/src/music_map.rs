//! Turns a Music Understanding analysis into Overtone's [`MusicMap`],
//! labeling its unlabeled sections from instrument activity and loudness.
//!
//! The labels are measurements, not judgments about the music: a breakdown
//! is a section where the drums or bass drop out, a drop is a full section
//! at the track's loudest. Thresholds were set on the testing ground; see
//! `engineering/plans/music-understanding.md`.

// Times, activity, and loudness are narrowed from the helper's f64 to the
// map's f32, which holds them to well under a millisecond and 0.01 LU.
#![allow(clippy::cast_possible_truncation)]

use std::cell::Cell;
use std::path::Path;
use std::time::Instant;

use overtone_audio::analysis::activity::{self, ACTIVITY_MODEL, ActivityResult};
use overtone_audio::analysis::beats::analyze_beat_structure_with_search_dirs;
use overtone_library::{Library, MapVersion, StoredMusicMap};
use overtone_model::{
    BeatStructure, Instrument, InstrumentLane, MusicMap, SectionKind, TimeRange, TrackId,
    TrackSection, TrackSections, activity_byte, activity_level, loudness_byte, loudness_lufs,
};

use serde::Serialize;
use ts_rs::TS;

use crate::CoreError;
use crate::apple::MusicAnalyzer;
use crate::apple::music::{AnalyzeOptions, Curve, MusicAnalysis, TimeSpan};
use crate::beat_cache::{self, BeatDirs};

/// The analysis that produced a map, stored beside it.
pub const ALGORITHM: &str = "apple-music-understanding";
/// Version of the map's derived parts (section labels, quantization, the
/// summary). Bump it when they change so stored maps are rebuilt.
pub const DERIVE_VERSION: u32 = 2;

/// What a stored Apple Music Understanding map must match to be current.
pub const MAP_VERSION: MapVersion<'static> = MapVersion {
    algorithm: ALGORITHM,
    version: DERIVE_VERSION,
};

/// Cross-platform algorithm (`Beat This!` + 8-band DSP sections + chunked
/// `umxhq` + `yamnet.onnx` on `rten`), used on Linux, Windows, and Macs
/// without Apple Music Understanding.
pub const LOCAL_ALGORITHM: &str = "overtone-rten-umxhq-yamnet";
/// Version of the cross-platform map's derived parts.
pub const LOCAL_DERIVE_VERSION: u32 = 1;

/// What a stored cross-platform map must match to be current.
pub const LOCAL_MAP_VERSION: MapVersion<'static> = MapVersion {
    algorithm: LOCAL_ALGORITHM,
    version: LOCAL_DERIVE_VERSION,
};

/// Seconds between curve values Overtone asks the helper for.
pub const CURVE_INTERVAL_SEC: f64 = 0.1;

/// `BeatStructure::model_used` for a beat grid from Music Understanding.
pub const BEAT_MODEL: &str = "apple_music_understanding";

/// Mean drum activity at or above which drums count as playing.
const DRUMS_IN: f32 = 0.45;
/// Mean bass activity at or above which bass counts as playing...
const BASS_IN: f32 = 0.35;
/// ...or this share of the track's median section bass, whichever is
/// lower, so tracks mixed with little bass still have full sections.
const BASS_IN_OF_MEDIAN: f32 = 0.6;
/// Loudness range below the loudest section that energy spans, in LU.
const ENERGY_RANGE_LU: f32 = 12.0;
/// How far below the loudest full section a full section can be and still
/// count as a drop, in LU.
const DROP_WITHIN_LU: f32 = 2.5;
/// Sections this many bars or shorter, between a breakdown and a full
/// section, are the build into it.
const SHORT_BUILD_BARS: usize = 4;

/// Builds a map from a full analysis. `None` when the analysis has no beat
/// grid or structure, which every successful full analysis has.
pub fn build(analysis: &MusicAnalysis) -> Option<MusicMap> {
    let rhythm = analysis.rhythm.as_ref()?;
    let structure = analysis.structure.as_ref()?;
    let duration = analysis
        .duration
        .or_else(|| structure.sections.last().map(|s| s.end))
        .unwrap_or(0.0);

    let mut curve_start = 0.0;
    let mut curve_interval = CURVE_INTERVAL_SEC;
    let mut note_curve = |curve: &Curve| {
        if curve.interval > 0.0 {
            curve_start = curve.start;
            curve_interval = curve.interval;
        }
    };
    let instruments: Vec<InstrumentLane> = Instrument::ALL
        .into_iter()
        .map(|instrument| {
            let activity = analysis
                .instruments
                .as_ref()
                .and_then(|all| all.get(instrument.as_str()));
            if let Some(activity) = activity {
                note_curve(&activity.activity);
            }
            InstrumentLane {
                instrument,
                spans: activity.map_or_else(Vec::new, |a| a.spans.iter().map(range).collect()),
                activity: activity.map_or_else(Vec::new, |a| {
                    a.activity
                        .values
                        .iter()
                        .map(|&v| activity_byte(v as f32))
                        .collect()
                }),
            }
        })
        .collect();
    let short_term = analysis
        .loudness
        .as_ref()
        .and_then(|l| l.short_term.as_ref());
    if let Some(curve) = short_term {
        note_curve(curve);
    }

    let mut map = MusicMap {
        duration_sec: duration as f32,
        bpm: rhythm.bpm.map(|b| b as f32),
        beats: rhythm.beats.iter().map(|&b| b as f32).collect(),
        bars: rhythm.bars.iter().map(|&b| b as f32).collect(),
        sections: Vec::new(),
        segment_starts: structure.segments.iter().map(|s| s.start as f32).collect(),
        phrase_starts: structure.phrases.iter().map(|s| s.start as f32).collect(),
        curve_start_sec: curve_start as f32,
        curve_interval_sec: curve_interval as f32,
        instruments,
        loudness: short_term.map_or_else(Vec::new, |c| {
            c.values.iter().map(|&v| loudness_byte(v as f32)).collect()
        }),
        integrated_lufs: analysis
            .loudness
            .as_ref()
            .and_then(|l| l.integrated)
            .map(|l| l as f32),
    };
    map.sections = label_sections(&map, &structure.sections);
    Some(map)
}

/// Runs a full analysis of `path` and builds its map, with the macOS build
/// that produced it. `None` when the framework found no beat grid or
/// structure.
pub fn analyze(
    analyzer: &mut MusicAnalyzer,
    path: &Path,
) -> Result<Option<(MusicMap, String)>, CoreError> {
    let options = AnalyzeOptions {
        analyses: None,
        curve_interval: Some(CURVE_INTERVAL_SEC),
    };
    let analysis = analyzer.analyze(path, &options)?;
    Ok(build(&analysis).map(|map| (map, analysis.os_build)))
}

/// Builds a map from cross-platform Beat This! + DSP sections + `umxhq` /
/// `yamnet.onnx` activity and `ebur128` loudness. `None` when no beats or
/// positive duration were found.
pub fn build_local(beats: &BeatStructure, activity: &ActivityResult) -> Option<MusicMap> {
    if beats.beats.is_empty() || activity.duration_sec <= 0.0 {
        return None;
    }
    let duration_sec = activity.duration_sec.max(beats.duration_sec);
    let bars: Vec<f32> = if beats.downbeats.len() >= 4 {
        beats.downbeats.clone()
    } else {
        beats.beats.iter().step_by(4).copied().collect()
    };

    let section_spans: Vec<TimeSpan> = if !beats.sections.is_empty() {
        beats
            .sections
            .iter()
            .map(|s| TimeSpan {
                start: f64::from(s.start_sec),
                end: f64::from(s.end_sec),
            })
            .collect()
    } else if !beats.phrase_boundaries.is_empty() {
        beats
            .phrase_boundaries
            .iter()
            .enumerate()
            .map(|(i, &start)| {
                let end = beats
                    .phrase_boundaries
                    .get(i + 1)
                    .copied()
                    .unwrap_or(duration_sec);
                TimeSpan {
                    start: f64::from(start),
                    end: f64::from(end),
                }
            })
            .collect()
    } else {
        vec![TimeSpan {
            start: 0.0,
            end: f64::from(duration_sec),
        }]
    };

    let lane = |instrument, values: &[f32], spans: &[TimeRange]| InstrumentLane {
        instrument,
        spans: spans.to_vec(),
        activity: values.iter().map(|&v| activity_byte(v)).collect(),
    };

    let instruments = vec![
        lane(Instrument::Vocal, &activity.vocals, &activity.vocal_spans),
        lane(Instrument::Drum, &activity.drums, &activity.drum_spans),
        lane(Instrument::Bass, &activity.bass, &activity.bass_spans),
        lane(Instrument::Other, &activity.other, &activity.other_spans),
    ];

    let phrase_starts: Vec<f32> = if beats.phrase_boundaries.is_empty() {
        section_spans.iter().map(|s| s.start as f32).collect()
    } else {
        beats.phrase_boundaries.clone()
    };

    let mut map = MusicMap {
        duration_sec,
        bpm: (beats.bpm > 0.0).then_some(beats.bpm),
        beats: beats.beats.clone(),
        bars,
        sections: Vec::new(),
        segment_starts: Vec::new(),
        phrase_starts,
        curve_start_sec: 0.0,
        curve_interval_sec: activity.curve_interval_sec,
        instruments,
        loudness: activity
            .short_term_lufs
            .iter()
            .map(|&v| loudness_byte(v))
            .collect(),
        integrated_lufs: activity.integrated_lufs,
    };
    map.sections = label_sections(&map, &section_spans);
    Some(map)
}

/// Progress for a track that needs local analysis.
#[derive(Debug, Clone, Copy, Serialize, TS)]
#[ts(export)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum TrackMapProgress {
    Preparing,
    Downloading {
        percent: u32,
        seconds_left: Option<u32>,
    },
    Analyzing {
        percent: u32,
        seconds_left: Option<u32>,
    },
    Finishing,
}

#[allow(clippy::cast_sign_loss)]
fn progress_estimate(done: usize, total: usize, start: Instant) -> (u32, Option<u32>) {
    let elapsed = start.elapsed().as_secs_f64();
    let fraction = done.min(total) as f64 / total as f64;
    let percent = (fraction * 100.0).floor() as u32;
    let seconds_left = (elapsed >= 1.0 && fraction > 0.0 && fraction < 1.0)
        .then(|| (elapsed * (1.0 - fraction) / fraction).ceil() as u32);
    (percent, seconds_left)
}

/// Runs cross-platform analysis (`Beat This!` + `umxhq` + `yamnet.onnx`) on
/// `path` and builds its [`MusicMap`]. Reuses the cached Beat This! structure
/// when `beat_dirs` is set.
pub fn analyze_local(
    path: &Path,
    beat_dirs: Option<&BeatDirs>,
    model_dir: &Path,
    audio_hash: Option<&str>,
    on_progress: &dyn Fn(TrackMapProgress),
) -> Result<Option<(MusicMap, String)>, CoreError> {
    let download_start = Cell::new(Instant::now());
    let models = activity::ensure_activity_models_with_progress(model_dir, &|done, total| {
        if done == 0 {
            download_start.set(Instant::now());
        }
        let (percent, seconds_left) = progress_estimate(done, total, download_start.get());
        on_progress(TrackMapProgress::Downloading {
            percent,
            seconds_left,
        });
    })
    .map_err(|message| overtone_audio::AudioError::Decode {
        path: path.to_path_buf(),
        message,
    })?;

    on_progress(TrackMapProgress::Preparing);
    let beats = match beat_dirs {
        Some(dirs) => beat_cache::beats(dirs, path, audio_hash).map_err(|message| {
            overtone_audio::AudioError::Decode {
                path: path.to_path_buf(),
                message,
            }
        })?,
        None => analyze_beat_structure_with_search_dirs(
            path,
            model_dir,
            &BeatDirs::bundled_model_dirs(),
        )?,
    };
    let inference_start = Cell::new(Instant::now());
    let activity = activity::analyze_activity_with_progress(path, &models, &|done, total| {
        if done == total {
            on_progress(TrackMapProgress::Finishing);
        } else {
            if done == 0 {
                inference_start.set(Instant::now());
            }
            let (percent, seconds_left) = progress_estimate(done, total, inference_start.get());
            on_progress(TrackMapProgress::Analyzing {
                percent,
                seconds_left,
            });
        }
    })?;
    let label = format!("{}+{ACTIVITY_MODEL}", beats.model_used);
    Ok(build_local(&beats, &activity).map(|map| (map, label)))
}

/// `map` as the library stores it under `version`.
pub fn to_stored_with_version(
    map: &MusicMap,
    version: MapVersion<'_>,
    os_build: &str,
    audio_hash: Option<&str>,
) -> StoredMusicMap {
    StoredMusicMap {
        algorithm: version.algorithm.to_owned(),
        version: version.version,
        os_build: os_build.to_owned(),
        audio_hash: audio_hash.map(str::to_owned),
        // A map holds only numbers and plain enums, so encoding can't fail.
        data: serde_json::to_vec(map).unwrap_or_default(),
        summary: Some(map.summary()),
        analyzed_at: 0,
    }
}

/// `map` as the library stores it.
pub fn to_stored(map: &MusicMap, os_build: &str, audio_hash: Option<&str>) -> StoredMusicMap {
    to_stored_with_version(map, MAP_VERSION, os_build, audio_hash)
}

/// Saves what one analysis of `track` found under `version`.
pub fn save_with_version(
    library: &mut Library,
    track: TrackId,
    version: MapVersion<'_>,
    found: Option<(&MusicMap, &str)>,
    audio_hash: Option<&str>,
) -> Result<(), CoreError> {
    let stored = match found {
        Some((map, os_build)) => to_stored_with_version(map, version, os_build, audio_hash),
        None => StoredMusicMap {
            algorithm: version.algorithm.to_owned(),
            version: version.version,
            os_build: String::new(),
            audio_hash: audio_hash.map(str::to_owned),
            data: Vec::new(),
            summary: None,
            analyzed_at: 0,
        },
    };
    library.save_music_map(track, &stored)?;
    Ok(())
}

/// Saves what one analysis of `track` found: its map and summary. The
/// framework's `beatsPerMinute` is not saved as the analyzed BPM: it is worse
/// than the mean interval of its own beats and half tempo on many drum and
/// bass tracks. The analyzed BPM comes from [`crate::beat_fusion::save`],
/// once Beat This! has settled the octave. With `None`, records that the
/// track was analyzed and had no map, so a library pass doesn't retry it
/// until the audio or [`DERIVE_VERSION`] changes.
pub fn save(
    library: &mut Library,
    track: TrackId,
    found: Option<(&MusicMap, &str)>,
    audio_hash: Option<&str>,
) -> Result<(), CoreError> {
    save_with_version(library, track, MAP_VERSION, found, audio_hash)
}

/// Whether `stored` was computed by `version` for `audio_hash` (when known).
pub fn is_current_for(
    stored: &StoredMusicMap,
    version: MapVersion<'_>,
    audio_hash: Option<&str>,
) -> bool {
    stored.algorithm == version.algorithm
        && stored.version == version.version
        && (audio_hash.is_none() || stored.audio_hash.as_deref() == audio_hash)
}

/// The stored map, if it matches `version` and `audio_hash` (when known).
pub fn fresh_for(
    stored: &StoredMusicMap,
    version: MapVersion<'_>,
    audio_hash: Option<&str>,
) -> Option<MusicMap> {
    is_current_for(stored, version, audio_hash)
        .then(|| serde_json::from_slice(&stored.data).ok())
        .flatten()
}

/// The stored map, if it was built by this version of Overtone from the
/// audio the track has now (`audio_hash`, when known).
pub fn fresh(stored: &StoredMusicMap, audio_hash: Option<&str>) -> Option<MusicMap> {
    fresh_for(stored, MAP_VERSION, audio_hash)
}

/// `track`'s stored map if `version` already analyzed the current audio:
/// - `None` when `version` hasn't analyzed this audio yet (no row, another
///   algorithm, an older version, or changed audio).
/// - `Some(None)` when `version` analyzed it and found no map.
/// - `Some(Some(map))` when `version` stored a map.
pub fn load_current_for(
    library: &Library,
    track: TrackId,
    version: MapVersion<'_>,
    audio_hash: Option<&str>,
) -> Result<Option<Option<MusicMap>>, CoreError> {
    Ok(library
        .music_map(track)?
        .filter(|stored| is_current_for(stored, version, audio_hash))
        .map(|stored| serde_json::from_slice(&stored.data).ok()))
}

/// `track`'s fresh stored map for `version`, if any.
pub fn load_for(
    library: &Library,
    track: TrackId,
    version: MapVersion<'_>,
    audio_hash: Option<&str>,
) -> Result<Option<MusicMap>, CoreError> {
    Ok(library
        .music_map(track)?
        .and_then(|stored| fresh_for(&stored, version, audio_hash)))
}

/// `track`'s fresh stored map from either Apple Music Understanding or the
/// cross-platform analyzer, if any.
pub fn load_any(
    library: &Library,
    track: TrackId,
    audio_hash: Option<&str>,
) -> Result<Option<MusicMap>, CoreError> {
    Ok(library.music_map(track)?.and_then(|stored| {
        fresh_for(&stored, MAP_VERSION, audio_hash)
            .or_else(|| fresh_for(&stored, LOCAL_MAP_VERSION, audio_hash))
    }))
}

/// The sections of each of `tracks` that has a fresh stored map. Never
/// analyzes a track.
pub fn sections(library: &Library, tracks: &[TrackId]) -> Result<Vec<TrackSections>, CoreError> {
    let mut found = Vec::new();
    for &track_id in tracks {
        let track = library.track(track_id)?;
        if let Some(map) = load_any(library, track_id, track.audio_hash.as_deref())? {
            found.push(TrackSections {
                track_id,
                sections: map.sections,
            });
        }
    }
    Ok(found)
}

/// `track`'s fresh stored map, if any.
pub fn load(
    library: &Library,
    track: TrackId,
    audio_hash: Option<&str>,
) -> Result<Option<MusicMap>, CoreError> {
    load_for(library, track, MAP_VERSION, audio_hash)
}

/// A beat structure entirely from `map`, for when Beat This! can't run.
pub fn beat_structure(map: &MusicMap) -> BeatStructure {
    let mut structure = BeatStructure {
        bpm: map.bpm.unwrap_or(0.0),
        beats: map.beats.clone(),
        downbeats: map.bars.clone(),
        phrase_boundaries: Vec::new(),
        sections: Vec::new(),
        duration_sec: map.duration_sec,
        model_used: BEAT_MODEL.to_owned(),
        grid_review: None,
    };
    apply_structure(&mut structure, map);
    structure
}

/// Replaces `structure`'s sections and phrase boundaries with `map`'s, which
/// follow the music's own bar-aligned parts. The beat grid stays.
pub fn apply_structure(structure: &mut BeatStructure, map: &MusicMap) {
    if map.sections.is_empty() {
        return;
    }
    structure.sections.clone_from(&map.sections);
    structure.phrase_boundaries = map.sections.iter().map(|s| s.start_sec).collect();
}

fn range(span: &TimeSpan) -> TimeRange {
    TimeRange {
        start_sec: span.start as f32,
        end_sec: span.end as f32,
    }
}

/// What a section sounds like, averaged over its length.
#[derive(Debug, Clone, Copy)]
struct Profile {
    drums: f32,
    bass: f32,
    lufs: f32,
    bars: usize,
}

impl Profile {
    fn full(self, bass_in: f32) -> bool {
        self.drums >= DRUMS_IN && self.bass >= bass_in
    }
}

fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

fn mean(values: impl Iterator<Item = f32>) -> Option<f32> {
    let (sum, count) = values.fold((0.0, 0u32), |(s, n), v| (s + v, n + 1));
    #[allow(clippy::cast_precision_loss)]
    (count > 0).then(|| sum / count as f32)
}

/// Mean of `curve` over `start..end`, mapping each byte with `level`.
fn curve_mean(map: &MusicMap, curve: &[u8], start: f32, end: f32, level: fn(u8) -> f32) -> f32 {
    let (Some(from), Some(to)) = (
        map.curve_index(start, curve.len()),
        map.curve_index(end - 1e-3, curve.len()),
    ) else {
        return 0.0;
    };
    mean(curve[from..=to.max(from)].iter().map(|&b| level(b))).unwrap_or(0.0)
}

fn profile(map: &MusicMap, start: f32, end: f32) -> Profile {
    let lane = |instrument| {
        map.lane(instrument).map_or(0.0, |l| {
            curve_mean(map, &l.activity, start, end, activity_level)
        })
    };
    Profile {
        drums: lane(Instrument::Drum),
        bass: lane(Instrument::Bass),
        lufs: if map.loudness.is_empty() {
            0.0
        } else {
            curve_mean(map, &map.loudness, start, end, loudness_lufs)
        },
        bars: map
            .bars
            .iter()
            .filter(|&&b| b >= start - 0.01 && b < end - 0.01)
            .count(),
    }
}

/// Labels each section:
///
/// - **Intro** and **Outro**: before the first and after the last full
///   section, one where drums and bass both play. Bass counts as playing at
///   0.35, or at 60% of the track's median section bass when that is lower.
/// - **Drop**: drums and bass playing, within 2.5 LU of the loudest such
///   section.
/// - **Verse**: drums and bass playing, quieter than that.
/// - **Breakdown**: drums or bass out, between full sections.
/// - **Buildup**: the last part of a breakdown run, right before a full
///   section, when the run has more than one section or it is short.
///
/// Energy is the section's loudness over the 12 LU below the loudest
/// section, 0 to 1.
fn label_sections(map: &MusicMap, spans: &[TimeSpan]) -> Vec<TrackSection> {
    let profiles: Vec<Profile> = spans
        .iter()
        .map(|s| profile(map, s.start as f32, s.end as f32))
        .collect();
    let bass_in =
        BASS_IN.min(BASS_IN_OF_MEDIAN * median(profiles.iter().map(|p| p.bass).collect()));
    let full = |p: &Profile| p.full(bass_in);
    let first_full = profiles.iter().position(full);
    let last_full = profiles.iter().rposition(full);
    let loudest_full = profiles
        .iter()
        .filter(|p| full(p))
        .map(|p| p.lufs)
        .reduce(f32::max);
    let loudest = profiles
        .iter()
        .map(|p| p.lufs)
        .reduce(f32::max)
        .unwrap_or(0.0);

    let kinds: Vec<SectionKind> = profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (Some(first), Some(last), Some(loudest_full)) =
                (first_full, last_full, loudest_full)
            else {
                return SectionKind::Verse;
            };
            if i < first {
                SectionKind::Intro
            } else if i > last {
                SectionKind::Outro
            } else if full(p) {
                if p.lufs >= loudest_full - DROP_WITHIN_LU {
                    SectionKind::Drop
                } else {
                    SectionKind::Verse
                }
            } else {
                let before_full = profiles.get(i + 1).is_some_and(full);
                let after_break = i > 0 && !full(&profiles[i - 1]);
                if before_full && (after_break || p.bars <= SHORT_BUILD_BARS) {
                    SectionKind::Buildup
                } else {
                    SectionKind::Breakdown
                }
            }
        })
        .collect();

    spans
        .iter()
        .zip(profiles)
        .zip(kinds)
        .map(|((span, p), kind)| TrackSection {
            start_sec: span.start as f32,
            end_sec: span.end as f32,
            kind,
            energy: (1.0 - (loudest - p.lufs) / ENERGY_RANGE_LU).clamp(0.0, 1.0),
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::cast_precision_loss, clippy::cast_sign_loss, clippy::float_cmp)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::apple::music::{InstrumentActivity, Loudness, Rhythm, Structure};

    /// A 16-bar-section track at 120 BPM (2 s bars): each tuple is a
    /// section's (drums, bass, LUFS).
    fn analysis(sections: &[(f64, f64, f64)]) -> MusicAnalysis {
        let section_sec = 32.0;
        let duration = section_sec * sections.len() as f64;
        let steps = (duration / 0.1).round() as usize;
        let at = |i: usize| sections[((i as f64 * 0.1) / section_sec) as usize];
        let curve = |f: &dyn Fn((f64, f64, f64)) -> f64| Curve {
            start: 0.0,
            interval: 0.1,
            values: (0..steps).map(|i| f(at(i))).collect(),
        };
        let lane = |f: &dyn Fn((f64, f64, f64)) -> f64| InstrumentActivity {
            spans: Vec::new(),
            activity: curve(f),
        };
        let spans: Vec<TimeSpan> = (0..sections.len())
            .map(|i| TimeSpan {
                start: i as f64 * section_sec,
                end: (i + 1) as f64 * section_sec,
            })
            .collect();
        MusicAnalysis {
            os_build: "26B131".into(),
            duration: Some(duration),
            rhythm: Some(Rhythm {
                beats: (0..(duration / 0.5) as usize)
                    .map(|i| i as f64 * 0.5)
                    .collect(),
                bars: (0..(duration / 2.0) as usize)
                    .map(|i| i as f64 * 2.0)
                    .collect(),
                bpm: Some(120.0),
            }),
            keys: None,
            structure: Some(Structure {
                sections: spans.clone(),
                segments: spans.clone(),
                phrases: spans,
            }),
            instruments: Some(BTreeMap::from([
                ("drum".to_owned(), lane(&|s| s.0)),
                ("bass".to_owned(), lane(&|s| s.1)),
            ])),
            loudness: Some(Loudness {
                integrated: Some(-9.0),
                peak: 0.0,
                short_term: Some(curve(&|s| s.2)),
            }),
            pace: None,
        }
    }

    fn kinds(sections: &[(f64, f64, f64)]) -> Vec<SectionKind> {
        build(&analysis(sections))
            .unwrap()
            .sections
            .iter()
            .map(|s| s.kind)
            .collect()
    }

    use SectionKind::{Breakdown, Buildup, Drop, Intro, Outro, Verse};

    #[test]
    fn labels_a_club_arrangement() {
        assert_eq!(
            kinds(&[
                (0.6, 0.0, -14.0), // drums only
                (0.7, 0.6, -8.5),
                (0.2, 0.1, -16.0),  // drums and bass out
                (0.5, 0.05, -13.0), // drums back, bass still out
                (0.7, 0.6, -8.4),
                (0.6, 0.0, -12.0), // bass out to the end
            ]),
            [Intro, Drop, Breakdown, Buildup, Drop, Outro]
        );
    }

    #[test]
    fn quieter_full_sections_are_verses() {
        assert_eq!(
            kinds(&[
                (0.7, 0.6, -11.0),
                (0.7, 0.7, -7.0),
                (0.3, 0.6, -12.0), // one section without drums
                (0.7, 0.6, -10.5),
            ]),
            [Verse, Drop, Breakdown, Verse]
        );
    }

    #[test]
    fn a_track_without_drums_and_bass_is_all_verse() {
        assert_eq!(
            kinds(&[(0.1, 0.0, -20.0), (0.2, 0.1, -18.0)]),
            [Verse, Verse]
        );
    }

    #[test]
    fn light_bass_still_counts_against_the_tracks_own_level() {
        assert_eq!(
            kinds(&[
                (0.1, 0.0, -14.0),
                (0.7, 0.2, -8.0),
                (0.1, 0.6, -9.0), // drums out
                (0.7, 0.2, -8.0),
            ]),
            [Intro, Drop, Breakdown, Drop]
        );
    }

    #[test]
    fn energy_spans_twelve_lu_below_the_loudest() {
        let map = build(&analysis(&[
            (0.6, 0.0, -25.0),
            (0.6, 0.4, -14.0),
            (0.7, 0.6, -8.0),
        ]))
        .unwrap();
        assert!(map.sections[0].energy < 0.01);
        assert!((map.sections[1].energy - 0.5).abs() < 0.02);
        assert!(map.sections[2].energy > 0.99);
        assert_eq!(map.lane(Instrument::Vocal).unwrap().activity.len(), 0);
        assert_eq!(map.lane(Instrument::Drum).unwrap().activity.len(), 960);
        assert!((map.curve_interval_sec - 0.1).abs() < 1e-6);
    }

    #[test]
    fn stored_maps_round_trip_while_fresh() {
        let map = build(&analysis(&[(0.6, 0.0, -14.0), (0.7, 0.6, -8.0)])).unwrap();
        let stored = to_stored(&map, "26B131", Some("abc"));
        assert_eq!(fresh(&stored, Some("abc")), Some(map.clone()));
        assert_eq!(fresh(&stored, None), Some(map));
        assert_eq!(fresh(&stored, Some("changed")), None);
        let old = StoredMusicMap {
            version: DERIVE_VERSION - 1,
            ..stored
        };
        assert_eq!(fresh(&old, Some("abc")), None);
    }

    #[test]
    fn structure_takes_the_maps_sections_and_keeps_its_grid() {
        let map = build(&analysis(&[(0.6, 0.0, -14.0), (0.7, 0.6, -8.0)])).unwrap();
        let mut structure = beat_structure(&map);
        assert_eq!(structure.model_used, BEAT_MODEL);
        assert_eq!(structure.downbeats.len(), 32);
        assert_eq!(structure.phrase_boundaries, vec![0.0, 32.0]);
        structure.beats = vec![1.0];
        apply_structure(&mut structure, &map);
        assert_eq!(structure.beats, vec![1.0]);
        assert_eq!(structure.sections[1].kind, Drop);
    }

    #[test]
    fn needs_a_grid_and_structure() {
        let mut partial = analysis(&[(0.7, 0.6, -9.0)]);
        partial.structure = None;
        assert!(build(&partial).is_none());
    }

    #[test]
    fn build_local_labels_sections_and_summarizes_vocals() {
        // 4 sections x 32 s = 128 s at 120 BPM (2 s bars):
        // 0..32: intro (no drums, no vocals)
        // 32..64: drop (drums + bass + vocals, loud)
        // 64..96: outro (no drums, quiet)
        // 96..128: outro (no drums, no vocals)
        let beats = BeatStructure {
            bpm: 120.0,
            beats: (0..256).map(|i| i as f32 * 0.5).collect(),
            downbeats: (0..64).map(|i| i as f32 * 2.0).collect(),
            phrase_boundaries: vec![0.0, 32.0, 64.0, 96.0],
            sections: Vec::new(),
            duration_sec: 128.0,
            model_used: "beat_this_small".to_owned(),
            grid_review: None,
        };
        let steps = 1280_usize;
        let mut drums = vec![0.1_f32; steps];
        let mut bass = vec![0.1_f32; steps];
        let mut vocals = vec![0.05_f32; steps];
        let other = vec![0.6_f32; steps];
        let mut lufs = vec![-16.0_f32; steps];
        for i in 320..640 {
            drums[i] = 0.85;
            bass[i] = 0.80;
            vocals[i] = 0.75;
            lufs[i] = -7.0;
        }
        let act = ActivityResult {
            duration_sec: 128.0,
            curve_interval_sec: 0.1,
            drums,
            drum_spans: vec![TimeRange {
                start_sec: 32.0,
                end_sec: 64.0,
            }],
            bass,
            bass_spans: vec![TimeRange {
                start_sec: 32.0,
                end_sec: 64.0,
            }],
            vocals,
            vocal_spans: vec![TimeRange {
                start_sec: 32.0,
                end_sec: 64.0,
            }],
            other,
            other_spans: vec![TimeRange {
                start_sec: 0.0,
                end_sec: 128.0,
            }],
            short_term_lufs: lufs,
            integrated_lufs: Some(-11.0),
        };
        let map = build_local(&beats, &act).expect("local map");
        let kinds: Vec<SectionKind> = map.sections.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, vec![Intro, Drop, Outro, Outro]);
        assert_eq!(map.phrase_starts, vec![0.0, 32.0, 64.0, 96.0]);
        let summary = map.summary();
        assert_eq!(summary.vocal_free_intro_bars, 16);
        assert_eq!(summary.vocal_free_outro_bars, 32);

        let stored = to_stored_with_version(&map, LOCAL_MAP_VERSION, "local", Some("h1"));
        assert_eq!(fresh_for(&stored, LOCAL_MAP_VERSION, Some("h1")), Some(map));
        assert_eq!(fresh(&stored, Some("h1")), None);
    }

    #[test]
    fn sections_come_only_from_maps_of_the_audio_a_track_has_now() {
        let mut lib = Library::open_in_memory().expect("open");
        let ids = ["/m/mapped.flac", "/m/changed.flac", "/m/none.flac"].map(|path| {
            lib.upsert_scanned(&overtone_library::ScannedTrack {
                path: path.into(),
                audio_hash: Some("h1".into()),
                ..overtone_library::ScannedTrack::default()
            })
            .expect("seed")
            .0
        });
        let drop = TrackSection {
            start_sec: 30.0,
            end_sec: 60.0,
            kind: Drop,
            energy: 1.0,
        };
        let map = MusicMap {
            duration_sec: 120.0,
            bpm: None,
            beats: Vec::new(),
            bars: Vec::new(),
            sections: vec![drop.clone()],
            segment_starts: Vec::new(),
            phrase_starts: Vec::new(),
            curve_start_sec: 0.0,
            curve_interval_sec: 0.1,
            instruments: Vec::new(),
            loudness: Vec::new(),
            integrated_lufs: None,
        };
        for (id, hash) in [(ids[0], "h1"), (ids[1], "old")] {
            save_with_version(
                &mut lib,
                id,
                LOCAL_MAP_VERSION,
                Some((&map, "local")),
                Some(hash),
            )
            .expect("save");
        }
        assert_eq!(
            sections(&lib, &ids).expect("sections"),
            [TrackSections {
                track_id: ids[0],
                sections: vec![drop],
            }]
        );
    }

    #[test]
    fn load_current_for_distinguishes_missing_empty_and_other_algorithms() {
        let mut lib = Library::open_in_memory().expect("open");
        let (id, _) = lib
            .upsert_scanned(&overtone_library::ScannedTrack {
                path: "/m/track.flac".into(),
                audio_hash: Some("h1".into()),
                ..overtone_library::ScannedTrack::default()
            })
            .expect("seed");

        assert_eq!(
            load_current_for(&lib, id, MAP_VERSION, Some("h1")).expect("missing"),
            None
        );

        let sample = MusicMap {
            duration_sec: 120.0,
            bpm: Some(128.0),
            beats: vec![0.0, 0.5],
            bars: vec![0.0],
            sections: Vec::new(),
            segment_starts: Vec::new(),
            phrase_starts: Vec::new(),
            curve_start_sec: 0.0,
            curve_interval_sec: 0.1,
            instruments: Vec::new(),
            loudness: Vec::new(),
            integrated_lufs: None,
        };
        save_with_version(
            &mut lib,
            id,
            LOCAL_MAP_VERSION,
            Some((&sample, "local")),
            Some("h1"),
        )
        .expect("save local");
        // Local map is current for LOCAL_MAP_VERSION, but not for MAP_VERSION.
        assert_eq!(
            load_current_for(&lib, id, LOCAL_MAP_VERSION, Some("h1")).expect("local"),
            Some(Some(sample.clone()))
        );
        assert_eq!(
            load_current_for(&lib, id, MAP_VERSION, Some("h1")).expect("not apple"),
            None
        );

        // An empty MAP_VERSION row means Music Understanding ran and found no map.
        save(&mut lib, id, None, Some("h1")).expect("save empty apple");
        assert_eq!(
            load_current_for(&lib, id, MAP_VERSION, Some("h1")).expect("empty apple"),
            Some(None)
        );
        // Stale audio hash needs reanalysis.
        assert_eq!(
            load_current_for(&lib, id, MAP_VERSION, Some("h2")).expect("stale"),
            None
        );
    }
}
