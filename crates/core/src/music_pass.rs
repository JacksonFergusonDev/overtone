//! Maps the whole library with Music Understanding, in the background.
//!
//! Each worker runs its own helper process and takes the next track from a
//! shared queue. Results come back to the calling thread, which owns the
//! library connection and saves each one as it arrives, so a cancelled or
//! interrupted pass keeps everything finished so far and the next pass
//! picks up the rest. Audio files are only read; maps and the analyzed BPM
//! stay in Overtone's database.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use overtone_library::Library;
use overtone_model::{MusicMap, TrackId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;
use crate::apple::MusicAnalyzer;
use crate::music_map::{self, MAP_VERSION};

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
}

impl Default for MusicPassOptions {
    fn default() -> Self {
        Self {
            sessions: DEFAULT_SESSIONS,
            cancel: None,
        }
    }
}

/// Progress after each track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct MusicPassProgress {
    pub done: u32,
    pub total: u32,
    pub track_id: TrackId,
}

/// Summary of a finished pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct MusicPassReport {
    /// Tracks analyzed, with or without a map.
    pub analyzed: u32,
    /// Tracks that got a map.
    pub mapped: u32,
    /// Tracks the framework couldn't read, with why. They aren't retried
    /// until the file changes.
    pub failed: Vec<MusicPassFailure>,
    /// Tracks left for the next pass.
    pub skipped: u32,
    pub cancelled: bool,
    /// Why the pass stopped early, such as the helper not starting.
    pub stopped: Option<String>,
    pub elapsed_ms: u64,
}

/// A track a pass couldn't analyze.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct MusicPassFailure {
    pub track_id: TrackId,
    pub message: String,
}

/// Tracks a pass should analyze: present ones with no current map.
pub fn pending_ids(library: &Library) -> Result<Vec<TrackId>, CoreError> {
    Ok(library.tracks_needing_music_map(MAP_VERSION)?)
}

/// Analyzes `ids` (every pending track for `None`) with Music Understanding
/// and saves each map. Check that the feature is ready first.
pub fn map_tracks(
    library: &mut Library,
    ids: Option<&[TrackId]>,
    options: &MusicPassOptions,
    on_progress: &(dyn Fn(MusicPassProgress) + Sync),
) -> Result<MusicPassReport, CoreError> {
    run(
        library,
        ids,
        options,
        MusicAnalyzer::start,
        music_map::analyze,
        on_progress,
    )
}

/// One track's outcome on its way to the saving thread.
struct Finished {
    track: TrackId,
    audio_hash: Option<String>,
    result: Result<Option<(MusicMap, String)>, String>,
}

/// [`map_tracks`] with the analyzer supplied, so tests can run without the
/// helper.
pub(crate) fn run<A>(
    library: &mut Library,
    ids: Option<&[TrackId]>,
    options: &MusicPassOptions,
    start: impl Fn() -> Result<A, CoreError> + Sync,
    analyze: impl Fn(&mut A, &Path) -> Result<Option<(MusicMap, String)>, CoreError> + Sync,
    on_progress: &(dyn Fn(MusicPassProgress) + Sync),
) -> Result<MusicPassReport, CoreError> {
    let started = Instant::now();
    let ids = match ids {
        Some(ids) => ids.to_vec(),
        None => pending_ids(library)?,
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
        mapped: 0,
        failed: Vec::new(),
        skipped: 0,
        cancelled: false,
        stopped: None,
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
                    let result = analyze(running, path).map_err(|err| {
                        // A failed request may leave the helper in a bad
                        // state; start a fresh one for the next track.
                        analyzer = None;
                        err.to_string()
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

        for finished in receiver {
            let found = match &finished.result {
                Ok(found) => found
                    .as_ref()
                    .map(|(map, os_build)| (map, os_build.as_str())),
                Err(message) => {
                    report.failed.push(MusicPassFailure {
                        track_id: finished.track,
                        message: message.clone(),
                    });
                    None
                }
            };
            music_map::save(
                library,
                finished.track,
                found,
                finished.audio_hash.as_deref(),
            )?;
            report.analyzed += 1;
            report.mapped += u32::from(found.is_some());
            on_progress(MusicPassProgress {
                done: report.analyzed,
                total,
                track_id: finished.track,
            });
        }
        Ok(())
    })?;
    report.stopped = stop_receiver.try_iter().next();
    report.skipped = total.saturating_sub(report.analyzed);
    report.cancelled = cancelled() && report.skipped > 0;
    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use overtone_library::ScannedTrack;
    use overtone_model::KeyBpmSource;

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

    fn library(names: &[&str]) -> (Library, Vec<TrackId>) {
        let mut library = Library::open_in_memory().expect("open");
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
        let (mut library, ids) = library(&["a", "b", "bad", "silent"]);
        let seen = Mutex::new(Vec::new());
        let report = run(
            &mut library,
            None,
            &MusicPassOptions::default(),
            || Ok(()),
            fake,
            &|p| seen.lock().expect("lock").push(p.done),
        )
        .expect("pass");
        assert_eq!((report.analyzed, report.mapped, report.skipped), (4, 2, 0));
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].track_id, ids[2]);
        assert!(!report.cancelled);
        let mut done = seen.into_inner().expect("lock");
        done.sort_unstable();
        assert_eq!(done, vec![1, 2, 3, 4]);

        let summaries = library.music_summaries(MAP_VERSION).expect("summaries");
        assert_eq!(summaries.len(), 2);
        let bpm = library.track(ids[0]).expect("track").key_bpm;
        assert_eq!(bpm.bpm, Some(124.0));
        assert_eq!(bpm.bpm_source, Some(KeyBpmSource::Analysis));

        // Failures and tracks with no map aren't retried.
        assert!(pending_ids(&library).expect("pending").is_empty());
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
            },
            || Ok(()),
            fake,
            &|_| {},
        )
        .expect("pass");
        assert!(report.cancelled);
        assert_eq!(report.skipped, 3);
    }
}
