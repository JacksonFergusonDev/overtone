//! Maps the whole library with Music Understanding, in the background.
//!
//! Each worker runs its own helper process and takes the next track from a
//! shared queue. Results come back to the calling thread, which owns the
//! library connection and saves each one as it arrives, so a cancelled or
//! interrupted pass keeps everything finished so far and the next pass
//! picks up the rest.
//!
//! Then each mapped track not yet compared gets Beat This!, one at a time
//! since both models use the Neural Engine, and the two grids are fused
//! (`beat_fusion`) so the library knows which tracks to check by ear.
//! Audio files are only read; maps, BPMs, and flags stay in Overtone's
//! database.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use overtone_apple_helper::HelperError;
use overtone_audio::analysis::activity::{self, ActivityModelPaths};
use overtone_audio::analysis::beats::is_model_result;
use overtone_library::{Library, MapVersion};
use overtone_model::{BeatStructure, MusicMap, TrackId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;
use crate::apple::MusicAnalyzer;
use crate::beat_cache::{self, BeatDirs};
use crate::beat_fusion;
use crate::music_map::{self, LOCAL_MAP_VERSION, MAP_VERSION};

/// Helper processes analyzing at once. Two gave 1.4 times the throughput of
/// one on an M3 and four gave 1.6 times, so two gets most of the gain and
/// leaves the Mac free for playback. See "Library pass" in
/// `engineering/plans/music-understanding.md`.
pub const DEFAULT_SESSIONS: usize = 2;

/// Tuning for [`map_tracks`].
#[derive(Debug, Clone)]
pub struct MusicPassOptions {
    pub sessions: usize,
    /// Set to `true` to stop. Tracks being analyzed finish and are saved.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Where Beat This! models and results live. `None` maps without
    /// comparing beat grids.
    pub beats: Option<BeatDirs>,
}

impl Default for MusicPassOptions {
    fn default() -> Self {
        Self {
            sessions: DEFAULT_SESSIONS,
            cancel: None,
            beats: None,
        }
    }
}

/// Which half of the pass a progress update is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum MusicPassStage {
    Mapping,
    /// Comparing Beat This! with the maps. `done` and `total` start over.
    Grids,
}

/// Progress after each track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct MusicPassProgress {
    pub done: u32,
    pub total: u32,
    /// The track just finished; `None` as the grid stage starts.
    pub track_id: Option<TrackId>,
    pub stage: MusicPassStage,
}

/// Summary of a finished pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct MusicPassReport {
    /// Tracks analyzed, with or without a map.
    pub analyzed: u32,
    /// Tracks that got a map.
    pub mapped: u32,
    /// Tracks analyzed without a failure, with or without a map. `analyzed`
    /// also counts files the framework couldn't read. Not part of the JSON.
    #[serde(skip)]
    #[ts(skip)]
    pub succeeded: u32,
    /// Tracks without a result, with why. One the framework couldn't read
    /// isn't retried until the file changes. One whose file was out of reach,
    /// or whose helper stopped, also counts as skipped and is.
    pub failed: Vec<MusicPassFailure>,
    /// Tracks left for the next pass.
    pub skipped: u32,
    pub cancelled: bool,
    /// Why the pass stopped early, such as the helper not starting.
    pub stopped: Option<String>,
    /// Tracks whose Beat This! and Music Understanding grids were compared.
    pub grids_checked: u32,
    /// Of those, the ones that disagree and are flagged to check by ear.
    pub grids_flagged: u32,
    /// Tracks Beat This! couldn't analyze. The next pass retries them.
    pub grid_failed: Vec<MusicPassFailure>,
    pub elapsed_ms: u64,
}

/// A track a pass couldn't analyze.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct MusicPassFailure {
    pub track_id: TrackId,
    pub message: String,
}

/// Tracks a pass should analyze: present ones with no current Apple map.
pub fn pending_ids(library: &Library) -> Result<Vec<TrackId>, CoreError> {
    Ok(library.tracks_needing_music_map(MAP_VERSION)?)
}

/// Tracks a cross-platform pass should analyze: present ones with no current
/// local (`Beat This!` + `umxhq` + `yamnet.onnx`) map.
pub fn pending_local_ids(library: &Library) -> Result<Vec<TrackId>, CoreError> {
    Ok(library.tracks_needing_music_map(LOCAL_MAP_VERSION)?)
}

/// Analyzes `ids` (every pending track for `None`) with Music Understanding,
/// saves each map, and compares beat grids when `options.beats` is set.
/// Check that the feature is ready first.
pub fn map_tracks(
    library: &mut Library,
    ids: Option<&[TrackId]>,
    options: &MusicPassOptions,
    on_progress: &(dyn Fn(MusicPassProgress) + Sync),
) -> Result<MusicPassReport, CoreError> {
    let beats = options.beats.as_ref().map(|dirs| {
        move |path: &Path, audio_hash: Option<&str>| beat_cache::beats(dirs, path, audio_hash)
    });
    run_with_version(
        library,
        ids,
        options,
        MAP_VERSION,
        MusicAnalyzer::start,
        |analyzer, path, _audio_hash| music_map::analyze(analyzer, path),
        beats,
        on_progress,
    )
}

type BeatGridFn = fn(&Path, Option<&str>) -> Result<BeatStructure, String>;

/// Cross-platform library mapping (`Beat This!` + 8-band DSP sections +
/// chunked `umxhq` + `yamnet.onnx` on `rten`) for Linux, Windows, and Macs
/// without Apple Music Understanding.
pub fn map_tracks_local(
    library: &mut Library,
    ids: Option<&[TrackId]>,
    options: &MusicPassOptions,
    model_dir: &Path,
    on_progress: &(dyn Fn(MusicPassProgress) + Sync),
) -> Result<MusicPassReport, CoreError> {
    let local_options = MusicPassOptions {
        // `rten` parallelizes internally across cores, so one worker at a time
        // avoids thread oversubscription and keeps peak memory around 200 MB.
        sessions: 1,
        cancel: options.cancel.clone(),
        beats: None,
    };
    let beat_dirs = options.beats.clone();
    let model_dir = model_dir.to_path_buf();
    let start = move || -> Result<ActivityModelPaths, CoreError> {
        activity::ensure_activity_models(&model_dir).map_err(|message| {
            overtone_audio::AudioError::Decode {
                path: model_dir.clone(),
                message,
            }
            .into()
        })
    };
    let analyze = move |models: &mut ActivityModelPaths, path: &Path, audio_hash: Option<&str>| {
        let beats = match beat_dirs.as_ref() {
            Some(dirs) => beat_cache::beats(dirs, path, audio_hash).map_err(|message| {
                overtone_audio::AudioError::Decode {
                    path: path.to_path_buf(),
                    message,
                }
            })?,
            None => overtone_audio::analysis::beats::analyze_beat_structure_with_search_dirs(
                path,
                models.yamnet.parent().unwrap_or(Path::new(".")),
                &BeatDirs::bundled_model_dirs(),
            )?,
        };
        let act = activity::analyze_activity_with_models(path, models)?;
        let label = format!("{}+{}", beats.model_used, activity::ACTIVITY_MODEL);
        Ok(music_map::build_local(&beats, &act).map(|map| (map, label)))
    };
    let no_beats: Option<BeatGridFn> = None;
    run_with_version(
        library,
        ids,
        &local_options,
        LOCAL_MAP_VERSION,
        start,
        analyze,
        no_beats,
        on_progress,
    )
}

/// One track's outcome on its way to the saving thread.
struct Finished {
    track: TrackId,
    audio_hash: Option<String>,
    result: Result<Option<(MusicMap, String)>, Failed>,
}

struct Failed {
    message: String,
    /// Whether the failure says nothing about the audio, so the track stays
    /// pending and keeps any map it has.
    retry: bool,
}

/// Whether `err` came from an unreachable file (such as one on an unplugged
/// drive) or the helper process, not from what is in the file.
fn is_temporary(err: &CoreError, path: &Path) -> bool {
    let helper_failed =
        matches!(err, CoreError::Apple(err) if !matches!(err, HelperError::Command { .. }));
    helper_failed || !crate::scan::is_readable(path)
}

/// [`map_tracks`] with the analyzer supplied, so tests can run without the
/// helper.
#[cfg(test)]
pub(crate) fn run<A>(
    library: &mut Library,
    ids: Option<&[TrackId]>,
    options: &MusicPassOptions,
    start: impl Fn() -> Result<A, CoreError> + Sync,
    analyze: impl Fn(&mut A, &Path) -> Result<Option<(MusicMap, String)>, CoreError> + Sync,
    beats: Option<impl Fn(&Path, Option<&str>) -> Result<BeatStructure, String>>,
    on_progress: &(dyn Fn(MusicPassProgress) + Sync),
) -> Result<MusicPassReport, CoreError> {
    run_with_version(
        library,
        ids,
        options,
        MAP_VERSION,
        start,
        |analyzer, path, _audio_hash| analyze(analyzer, path),
        beats,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_with_version<A>(
    library: &mut Library,
    ids: Option<&[TrackId]>,
    options: &MusicPassOptions,
    version: MapVersion<'_>,
    start: impl Fn() -> Result<A, CoreError> + Sync,
    analyze: impl Fn(&mut A, &Path, Option<&str>) -> Result<Option<(MusicMap, String)>, CoreError>
    + Sync,
    beats: Option<impl Fn(&Path, Option<&str>) -> Result<BeatStructure, String>>,
    on_progress: &(dyn Fn(MusicPassProgress) + Sync),
) -> Result<MusicPassReport, CoreError> {
    let started = Instant::now();
    let chosen = ids;
    let ids = match ids {
        Some(ids) => ids.to_vec(),
        None => library.tracks_needing_music_map(version)?,
    };
    let jobs: Vec<(TrackId, PathBuf, Option<String>)> = ids
        .iter()
        .map(|&id| {
            let track = library.track(id)?;
            Ok((id, PathBuf::from(track.path), track.audio_hash))
        })
        .collect::<Result<_, CoreError>>()?;
    let total = u32::try_from(jobs.len()).unwrap_or(u32::MAX);
    let mut report = MusicPassReport {
        analyzed: 0,
        succeeded: 0,
        mapped: 0,
        failed: Vec::new(),
        skipped: 0,
        cancelled: false,
        stopped: None,
        grids_checked: 0,
        grids_flagged: 0,
        grid_failed: Vec::new(),
        elapsed_ms: 0,
    };
    let cancelled = || {
        options
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel::<Finished>();
    let (stop_sender, stop_receiver) = mpsc::channel::<String>();
    let mut retry = 0;
    let sessions = options.sessions.clamp(1, jobs.len().max(1));

    std::thread::scope(|scope| -> Result<(), CoreError> {
        for _ in 0..sessions {
            let sender = sender.clone();
            let stop_sender = stop_sender.clone();
            let (jobs, next, start, analyze, cancelled) =
                (&jobs, &next, &start, &analyze, &cancelled);
            scope.spawn(move || {
                let mut analyzer: Option<A> = None;
                loop {
                    if cancelled() {
                        return;
                    }
                    let Some((track, path, audio_hash)) =
                        jobs.get(next.fetch_add(1, Ordering::Relaxed))
                    else {
                        return;
                    };
                    let running = match analyzer.as_mut() {
                        Some(running) => running,
                        None => match start() {
                            Ok(started) => analyzer.insert(started),
                            Err(err) => {
                                // The track goes back to the next pass.
                                let _ = stop_sender.send(err.to_string());
                                return;
                            }
                        },
                    };
                    let result = analyze(running, path, audio_hash.as_deref()).map_err(|err| {
                        // A failed request may leave the helper in a bad
                        // state; start a fresh one for the next track.
                        analyzer = None;
                        Failed {
                            message: err.to_string(),
                            retry: is_temporary(&err, path),
                        }
                    });
                    let finished = Finished {
                        track: *track,
                        audio_hash: audio_hash.clone(),
                        result,
                    };
                    // The receiver only hangs up after a save error.
                    if sender.send(finished).is_err() {
                        return;
                    }
                }
            });
        }
        drop(sender);
        drop(stop_sender);

        for (done, finished) in (1..).zip(receiver) {
            let progress = MusicPassProgress {
                done,
                total,
                track_id: Some(finished.track),
                stage: MusicPassStage::Mapping,
            };
            let found = match &finished.result {
                Ok(found) => found
                    .as_ref()
                    .map(|(map, os_build)| (map, os_build.as_str())),
                Err(failed) => {
                    report.failed.push(MusicPassFailure {
                        track_id: finished.track,
                        message: failed.message.clone(),
                    });
                    if failed.retry {
                        retry += 1;
                        on_progress(progress);
                        continue;
                    }
                    None
                }
            };
            music_map::save_with_version(
                library,
                finished.track,
                version,
                found,
                finished.audio_hash.as_deref(),
            )?;
            report.analyzed += 1;
            report.succeeded += u32::from(finished.result.is_ok());
            report.mapped += u32::from(found.is_some());
            on_progress(progress);
        }
        Ok(())
    })?;
    report.stopped = stop_receiver.try_iter().next();
    report.skipped = total.saturating_sub(report.analyzed);
    let mut grids_left = false;
    if let Some(beats) = beats {
        grids_left = check_grids(
            library,
            chosen,
            &beats,
            &cancelled,
            &mut report,
            on_progress,
        )?;
    }
    report.cancelled = cancelled() && (report.skipped > retry || grids_left);
    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

/// Compares Beat This! with the map of each of `ids` (for `None`, every
/// mapped track not yet compared), one at a time. Returns whether it was
/// cancelled with tracks left.
fn check_grids(
    library: &mut Library,
    ids: Option<&[TrackId]>,
    beats: &impl Fn(&Path, Option<&str>) -> Result<BeatStructure, String>,
    cancelled: &impl Fn() -> bool,
    report: &mut MusicPassReport,
    on_progress: &(dyn Fn(MusicPassProgress) + Sync),
) -> Result<bool, CoreError> {
    let ids = match ids {
        Some(ids) => ids.to_vec(),
        None => {
            library.tracks_needing_grid_check(MAP_VERSION, beat_fusion::BPM_ANALYZER.version)?
        }
    };
    let mut jobs = Vec::new();
    for id in ids {
        let track = library.track(id)?;
        if let Some(map) = music_map::load(library, id, track.audio_hash.as_deref())? {
            jobs.push((id, PathBuf::from(track.path), track.audio_hash, map));
        }
    }
    if jobs.is_empty() {
        return Ok(false);
    }
    let total = u32::try_from(jobs.len()).unwrap_or(u32::MAX);
    let progress = |done: u32, track_id: Option<TrackId>| {
        on_progress(MusicPassProgress {
            done,
            total,
            track_id,
            stage: MusicPassStage::Grids,
        });
    };
    progress(0, None);
    for (done, (id, path, audio_hash, map)) in (1..).zip(jobs) {
        if cancelled() {
            return Ok(true);
        }
        let found = beats(&path, audio_hash.as_deref());
        if library.track(id)?.audio_hash != audio_hash {
            // The file was replaced and rescanned meanwhile, so this result
            // and the map belong to the old audio. The next pass redoes both.
            progress(done, Some(id));
            continue;
        }
        match found {
            Ok(found) if is_model_result(&found) => {
                let fusion = beat_fusion::combine(found, true, Some(&map));
                if fusion.compared() {
                    beat_fusion::save(library, id, &fusion)?;
                } else {
                    // Nothing to compare, so an earlier flag no longer holds.
                    library.save_grid_review(id, None)?;
                    library.save_grid_check(id, beat_fusion::BPM_ANALYZER.version)?;
                }
                report.grids_checked += 1;
                report.grids_flagged += u32::from(fusion.review().is_some());
            }
            Ok(_) => report.grid_failed.push(MusicPassFailure {
                track_id: id,
                message: "the Beat This! models couldn't be loaded".to_owned(),
            }),
            Err(message) => report.grid_failed.push(MusicPassFailure {
                track_id: id,
                message,
            }),
        }
        progress(done, Some(id));
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use overtone_apple_helper::HelperError;
    use overtone_library::ScannedTrack;

    use super::*;

    fn map(bpm: f32) -> MusicMap {
        MusicMap {
            duration_sec: 8.0,
            bpm: Some(bpm),
            beats: (0..16).map(|i| i as f32 * 0.5).collect(),
            bars: vec![0.0, 2.0, 4.0, 6.0],
            sections: Vec::new(),
            segment_starts: Vec::new(),
            phrase_starts: Vec::new(),
            curve_start_sec: 0.0,
            curve_interval_sec: 0.1,
            instruments: Vec::new(),
            loudness: Vec::new(),
            integrated_lufs: None,
        }
    }

    type Beats = fn(&Path, Option<&str>) -> Result<BeatStructure, String>;
    const NO_BEATS: Option<Beats> = None;

    /// Beats at `interval`, as Beat This! would return them. `broken` fails.
    fn fake_beats(path: &Path, interval: f32) -> Result<BeatStructure, String> {
        if path.file_stem().is_some_and(|name| name == "broken") {
            return Err("unreadable".into());
        }
        let beats: Vec<f32> = (0..16).map(|i| i as f32 * interval).collect();
        Ok(BeatStructure {
            bpm: 60.0 / interval,
            downbeats: beats.iter().copied().step_by(4).collect(),
            beats,
            phrase_boundaries: Vec::new(),
            sections: Vec::new(),
            duration_sec: 8.0,
            model_used: "beat_this_small_coreml".to_owned(),
            grid_review: None,
        })
    }

    /// Matches the fake map's 0.5 s grid.
    fn agreeing(path: &Path, _: Option<&str>) -> Result<BeatStructure, String> {
        fake_beats(path, 0.5)
    }

    /// A tempo unrelated to the fake map's.
    fn disagreeing(path: &Path, _: Option<&str>) -> Result<BeatStructure, String> {
        fake_beats(path, 0.4)
    }

    fn pass(library: &mut Library, ids: Option<&[TrackId]>, beats: Beats) -> MusicPassReport {
        run(
            library,
            ids,
            &MusicPassOptions::default(),
            || Ok(()),
            fake,
            Some(beats),
            &|_| {},
        )
        .expect("pass")
    }

    #[test]
    fn compares_each_mapped_track_once() {
        let (mut library, ids) = library(&["a", "silent", "broken"]);
        let report = pass(&mut library, None, disagreeing);
        assert_eq!((report.grids_checked, report.grids_flagged), (1, 1));
        assert_eq!(report.grid_failed.len(), 1);
        assert_eq!(report.grid_failed[0].track_id, ids[2]);
        let flagged = library.track(ids[0]).expect("track").key_bpm.bpm_review;
        assert!(flagged.is_some());

        // Only the track Beat This! couldn't read is retried.
        let again = pass(&mut library, None, agreeing);
        assert_eq!((again.analyzed, again.grids_checked), (0, 0));
        assert_eq!(again.grid_failed.len(), 1);

        // Asking for a track compares it again and clears the flag.
        let asked = pass(&mut library, Some(&ids[..1]), agreeing);
        assert_eq!((asked.grids_checked, asked.grids_flagged), (1, 0));
        let track = library.track(ids[0]).expect("track");
        assert_eq!(track.key_bpm.bpm_review, None);
        assert_eq!(track.key_bpm.bpm, Some(120.0));
    }

    #[test]
    fn tracks_mapped_earlier_are_compared_later() {
        let (mut library, ids) = library(&["a", "b"]);
        run(
            &mut library,
            None,
            &MusicPassOptions::default(),
            || Ok(()),
            fake,
            NO_BEATS,
            &|_| {},
        )
        .expect("map only");
        let seen = Mutex::new(Vec::new());
        let report = run(
            &mut library,
            None,
            &MusicPassOptions::default(),
            || Ok(()),
            fake,
            Some(agreeing as Beats),
            &|p| seen.lock().expect("lock").push((p.stage, p.done, p.total)),
        )
        .expect("pass");
        assert_eq!((report.analyzed, report.grids_checked), (0, 2));
        assert_eq!(
            seen.into_inner().expect("lock"),
            (0..=2)
                .map(|done| (MusicPassStage::Grids, done, 2))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            library.track(ids[1]).expect("track").key_bpm.bpm,
            Some(120.0)
        );

        // A new map is due again.
        music_map::save(
            &mut library,
            ids[1],
            Some((&map(120.0), "26B131")),
            Some("hash-b"),
        )
        .expect("save");
        assert_eq!(pass(&mut library, None, agreeing).grids_checked, 1);
    }

    fn library(names: &[&str]) -> (Library, Vec<TrackId>) {
        let library = Library::open_in_memory().expect("open");
        let ids = names
            .iter()
            .map(|name| {
                library
                    .upsert_scanned(&ScannedTrack {
                        path: format!("/m/{name}.flac"),
                        audio_hash: Some(format!("hash-{name}")),
                        ..ScannedTrack::default()
                    })
                    .expect("insert")
                    .0
            })
            .collect();
        (library, ids)
    }

    /// A fake analyzer: `bad` fails, `silent` has no map, the rest get one.
    fn fake(_: &mut (), path: &Path) -> Result<Option<(MusicMap, String)>, CoreError> {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        match name {
            "bad" => Err(CoreError::Worker("unreadable".into())),
            "silent" => Ok(None),
            _ => Ok(Some((map(124.0), "26B131".into()))),
        }
    }

    #[test]
    fn maps_pending_tracks_and_remembers_failures() {
        let (mut library, mut ids) = library(&["a", "b", "silent"]);
        let dir = tempfile::TempDir::new().expect("tempdir");
        ids.insert(2, add_file(&mut library, dir.path(), "bad"));
        let seen = Mutex::new(Vec::new());
        let report = run(
            &mut library,
            None,
            &MusicPassOptions::default(),
            || Ok(()),
            fake,
            NO_BEATS,
            &|p| seen.lock().expect("lock").push(p.done),
        )
        .expect("pass");
        assert_eq!((report.analyzed, report.mapped, report.skipped), (4, 2, 0));
        assert_eq!(report.succeeded, 3);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].track_id, ids[2]);
        assert!(!report.cancelled);
        let mut done = seen.into_inner().expect("lock");
        done.sort_unstable();
        assert_eq!(done, vec![1, 2, 3, 4]);

        let summaries = library.music_summaries(MAP_VERSION).expect("summaries");
        assert_eq!(summaries.len(), 2);
        // The framework's BPM isn't saved; the fused grid supplies it.
        assert_eq!(library.track(ids[0]).expect("track").key_bpm.bpm, None);

        // Failures and tracks with no map aren't retried.
        assert!(pending_ids(&library).expect("pending").is_empty());
    }

    /// Adds a track whose file exists.
    fn add_file(library: &mut Library, dir: &Path, name: &str) -> TrackId {
        let path = dir.join(format!("{name}.flac"));
        std::fs::write(&path, b"audio").expect("write");
        library
            .upsert_scanned(&ScannedTrack {
                path: path.display().to_string(),
                audio_hash: Some(format!("hash-{name}")),
                ..ScannedTrack::default()
            })
            .expect("insert")
            .0
    }

    #[test]
    fn a_track_whose_file_is_out_of_reach_is_left_for_later() {
        // No file is at `/m/bad.flac`, as when its drive is unplugged.
        let (mut library, ids) = library(&["a", "bad"]);
        let seen = Mutex::new(Vec::new());
        let report = run(
            &mut library,
            None,
            &MusicPassOptions::default(),
            || Ok(()),
            fake,
            NO_BEATS,
            &|p| seen.lock().expect("lock").push(p.done),
        )
        .expect("pass");
        assert_eq!((report.analyzed, report.skipped), (1, 1));
        assert_eq!((report.succeeded, report.failed.len()), (1, 1));
        assert!(!report.cancelled);
        let mut done = seen.into_inner().expect("lock");
        done.sort_unstable();
        assert_eq!(done, [1, 2]);
        assert_eq!(pending_ids(&library).expect("pending"), [ids[1]]);

        // Asking for it again doesn't replace the map it already has.
        let hash = Some("hash-bad");
        music_map::save(&mut library, ids[1], Some((&map(120.0), "26B131")), hash).expect("save");
        pass(&mut library, Some(&ids[1..]), agreeing);
        assert!(
            music_map::load(&library, ids[1], hash)
                .expect("load")
                .is_some()
        );
    }

    #[test]
    fn a_helper_crash_leaves_the_track_for_later() {
        let (mut library, _) = library(&[]);
        let dir = tempfile::TempDir::new().expect("tempdir");
        let id = add_file(&mut library, dir.path(), "crash");
        let report = run(
            &mut library,
            None,
            &MusicPassOptions::default(),
            || Ok(()),
            |(), _| Err(CoreError::Apple(HelperError::Exited)),
            NO_BEATS,
            &|_| {},
        )
        .expect("pass");
        assert_eq!((report.analyzed, report.failed.len()), (0, 1));
        assert_eq!(pending_ids(&library).expect("pending"), [id]);
    }

    #[test]
    fn a_grid_of_audio_replaced_meanwhile_is_not_recorded() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let db = dir.path().join("library.sqlite");
        let mut library = Library::open(&db).expect("open");
        let id = add_file(&mut library, dir.path(), "a");
        let replace = |_: &Path, _: Option<&str>| {
            let other = Library::open(&db).expect("open again");
            other
                .upsert_scanned(&ScannedTrack {
                    path: dir.path().join("a.flac").display().to_string(),
                    file_size: 99,
                    audio_hash: Some("replaced".into()),
                    ..ScannedTrack::default()
                })
                .expect("replace");
            fake_beats(Path::new("a"), 0.4)
        };
        let report = run(
            &mut library,
            None,
            &MusicPassOptions::default(),
            || Ok(()),
            fake,
            Some(replace),
            &|_| {},
        )
        .expect("pass");
        assert_eq!(report.grids_checked, 0);
        assert_eq!(library.track(id).expect("track").key_bpm.bpm_review, None);
    }

    #[test]
    fn a_helper_that_wont_start_leaves_tracks_for_later() {
        let (mut library, _) = library(&["a", "b"]);
        let report = run(
            &mut library,
            None,
            &MusicPassOptions::default(),
            || Err::<(), _>(CoreError::Worker("no helper".into())),
            fake,
            NO_BEATS,
            &|_| {},
        )
        .expect("pass");
        assert_eq!((report.analyzed, report.skipped), (0, 2));
        assert_eq!(
            report.stopped.as_deref(),
            Some("couldn't start worker threads: no helper")
        );
        assert_eq!(pending_ids(&library).expect("pending").len(), 2);
    }

    #[test]
    fn cancelling_stops_before_the_next_track() {
        let (mut library, _) = library(&["a", "b", "c"]);
        let cancel = Arc::new(AtomicBool::new(true));
        let report = run(
            &mut library,
            None,
            &MusicPassOptions {
                sessions: 1,
                cancel: Some(Arc::clone(&cancel)),
                beats: None,
            },
            || Ok(()),
            fake,
            NO_BEATS,
            &|_| {},
        )
        .expect("pass");
        assert!(report.cancelled);
        assert_eq!(report.skipped, 3);
    }
}
