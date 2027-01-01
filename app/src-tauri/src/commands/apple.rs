//! Which Apple on-device features this Mac can use (`overtone-apple`).
//!
//! The probe can take a few seconds the first time after an OS or app
//! update, so it runs off the main thread, and its answer is kept for the
//! rest of the session. The webview hides every Apple feature until it
//! answers, and only shows ones that are `ready`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use overtone_core::apple::{self, AppleFeatureState, AppleFeatures, MusicAnalyzer};
use overtone_core::beat_cache::BeatDirs;
use overtone_core::model::{MusicMap, MusicSummary, TrackId};
use overtone_core::music_pass::{self, MusicPassOptions, MusicPassProgress, MusicPassReport};
use overtone_core::{CoreError, library::Library, music_map};
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, Runtime, State};
use ts_rs::TS;

use super::join_error;
use crate::error::CommandError;
use crate::state::AppState;

#[tauri::command(async)]
pub fn apple_features(state: State<'_, AppState>, refresh: Option<bool>) -> AppleFeatures {
    features(&state, refresh.unwrap_or(false))
}

/// The cached answer, or a new probe when there is none or `refresh` is
/// set. `refresh` also discards the on-disk cache, for Settings' "Check
/// again" after the DJ fixes something.
pub(crate) fn features(state: &AppState, refresh: bool) -> AppleFeatures {
    if !refresh && let Some(known) = state.apple_features() {
        return known;
    }
    if refresh {
        let _ = std::fs::remove_file(state.apple_cache_file());
    }
    let caps = apple::capabilities(Some(state.apple_cache_file()));
    let features = AppleFeatures::from(&caps);
    log::info!(
        "Apple features: Music Understanding {:?}, Foundation Models {:?} ({})",
        features.music_understanding.state,
        features.foundation_models.state,
        caps.helper.as_deref().unwrap_or("no helper"),
    );
    state.set_apple_features(features.clone());
    features
}

/// `track_id`'s musical map: beats, labeled sections, and instrument
/// activity. Analyzes the track (a few seconds) when no current map is
/// stored. `None` when Music Understanding isn't ready on this Mac or the
/// analysis found nothing.
#[tauri::command]
pub async fn track_music_map<R: Runtime>(
    app: AppHandle<R>,
    track_id: TrackId,
    on_progress: Channel<music_map::TrackMapProgress>,
) -> Result<Option<TrackMusicMap>, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let map = music_map_for(&state, track_id, &|progress| {
            let _ = on_progress.send(progress);
        })?;
        // This answer has whatever map a paired desktop just sent.
        state.forget_changed_music_map(track_id);
        let Some(map) = map else {
            return Ok(None);
        };
        let algorithm = state.with_library(|library| {
            Ok(library.music_map(track_id)?.map(|stored| stored.algorithm))
        })?;
        let source = if algorithm.as_deref() == Some(music_map::ALGORITHM) {
            MapSource::MusicUnderstanding
        } else {
            MapSource::Overtone
        };
        Ok(Some(TrackMusicMap { source, map }))
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// What made a track's map. Music Understanding (a Mac on macOS 27, or a
/// phone's paired Mac) finds sections and drops far better than Overtone's
/// own analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MapSource {
    MusicUnderstanding,
    Overtone,
}

/// A track's map and what made it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct TrackMusicMap {
    pub source: MapSource,
    pub map: MusicMap,
}

/// The stored map, or a new analysis when Music Understanding is ready
/// (replacing any non-Music Understanding map). Blocks for the analysis;
/// call it off the main thread. Analysis failures are logged and keep any
/// previously stored map, since the map only adds to what the app already
/// shows.
pub(crate) fn music_map_for(
    state: &AppState,
    track_id: TrackId,
    on_progress: &dyn Fn(music_map::TrackMapProgress),
) -> Result<Option<MusicMap>, CommandError> {
    music_map_for_with(state, track_id, on_progress, analyze_with_apple)
}

fn analyze_with_apple(
    analyzer: &mut Option<MusicAnalyzer>,
    path: &Path,
) -> Result<Option<(MusicMap, String)>, String> {
    if analyzer.is_none() {
        *analyzer = Some(
            MusicAnalyzer::start()
                .map_err(|err| format!("Music Understanding helper didn't start: {err}"))?,
        );
    }
    let Some(running) = analyzer.as_mut() else {
        return Ok(None);
    };
    match music_map::analyze(running, path) {
        Ok(found) => Ok(found),
        Err(err) => {
            // A failed request may have left the helper in a bad state;
            // start a fresh one next time.
            *analyzer = None;
            Err(format!(
                "Music Understanding couldn't analyze {}: {err}",
                path.display()
            ))
        }
    }
}

pub(crate) fn music_map_for_with(
    state: &AppState,
    track_id: TrackId,
    on_progress: &dyn Fn(music_map::TrackMapProgress),
    analyze_apple: impl FnOnce(
        &mut Option<MusicAnalyzer>,
        &Path,
    ) -> Result<Option<(MusicMap, String)>, String>,
) -> Result<Option<MusicMap>, CommandError> {
    let apple_ready = features(state, false).music_understanding.state == AppleFeatureState::Ready;
    super::companion::fetch_desktop_music_map(state, track_id);
    if !apple_ready {
        let (path, audio_hash, current) = state.with_library(|library| {
            let track = library.track(track_id)?;
            let hash = track.audio_hash.as_deref();
            let current =
                music_map::load_current_for(library, track_id, music_map::MAP_VERSION, hash)?.or(
                    music_map::load_current_for(
                        library,
                        track_id,
                        music_map::LOCAL_MAP_VERSION,
                        hash,
                    )?,
                );
            Ok((PathBuf::from(track.path), track.audio_hash, current))
        })?;
        if let Some(map) = current {
            return Ok(map);
        }
        on_progress(music_map::TrackMapProgress::Preparing);
        let _guard = state
            .local_music_analyzer()
            .lock()
            .map_err(|_| CommandError::internal("local music analyzer lock poisoned"))?;
        // Another request may have analyzed it while this one waited.
        let current = state.with_library(|library| {
            let hash = audio_hash.as_deref();
            Ok(
                music_map::load_current_for(library, track_id, music_map::MAP_VERSION, hash)?.or(
                    music_map::load_current_for(
                        library,
                        track_id,
                        music_map::LOCAL_MAP_VERSION,
                        hash,
                    )?,
                ),
            )
        })?;
        if let Some(map) = current {
            return Ok(map);
        }
        let playable = super::companion::resolve_playable_path(
            state.library_path(),
            state.companion_cache_dir(),
            track_id,
            path.clone(),
        );
        let path = match playable {
            Ok(path) => path,
            Err(err) => {
                log::warn!("Music map couldn't get {}: {}", path.display(), err.message);
                return Ok(None);
            }
        };
        let beats = state.beat_dirs();
        match music_map::analyze_local(
            &path,
            Some(&beats),
            &beats.models,
            audio_hash.as_deref(),
            on_progress,
        ) {
            Ok(Some((map, label))) => {
                state.with_library(|library| {
                    music_map::save_with_version(
                        library,
                        track_id,
                        music_map::LOCAL_MAP_VERSION,
                        Some((&map, &label)),
                        audio_hash.as_deref(),
                    )
                })?;
                return Ok(Some(map));
            }
            Ok(None) => {
                state.with_library(|library| {
                    music_map::save_with_version(
                        library,
                        track_id,
                        music_map::LOCAL_MAP_VERSION,
                        None,
                        audio_hash.as_deref(),
                    )
                })?;
                return Ok(None);
            }
            Err(err) => {
                log::warn!(
                    "Cross-platform music map couldn't analyze {}: {err}",
                    path.display()
                );
                return Ok(None);
            }
        }
    }
    let (path, audio_hash, current, fallback) = state.with_library(|library| {
        let track = library.track(track_id)?;
        let hash = track.audio_hash.as_deref();
        let current = music_map::load_current_for(library, track_id, music_map::MAP_VERSION, hash)?;
        let fallback = if current.is_none() {
            music_map::load_for(library, track_id, music_map::LOCAL_MAP_VERSION, hash)?
        } else {
            None
        };
        Ok((
            PathBuf::from(track.path),
            track.audio_hash,
            current,
            fallback,
        ))
    })?;
    if let Some(map) = current {
        return Ok(map);
    }
    let mut analyzer = state
        .music_analyzer()
        .lock()
        .map_err(|_| CommandError::internal("music analyzer lock poisoned"))?;
    // Another request may have analyzed it while this one waited.
    if let Some(map) = state.with_library(|library| {
        music_map::load_current_for(
            library,
            track_id,
            music_map::MAP_VERSION,
            audio_hash.as_deref(),
        )
    })? {
        return Ok(map);
    }
    match analyze_apple(&mut analyzer, &path) {
        Ok(Some((map, os_build))) => {
            state.with_library(|library| {
                music_map::save(
                    library,
                    track_id,
                    Some((&map, &os_build)),
                    audio_hash.as_deref(),
                )
            })?;
            state.note_changed_music_maps([track_id]);
            Ok(Some(map))
        }
        Ok(None) => {
            state.with_library(|library| {
                music_map::save(library, track_id, None, audio_hash.as_deref())
            })?;
            state.note_changed_music_maps([track_id]);
            Ok(None)
        }
        Err(err) => {
            log::warn!("{err}");
            Ok(fallback)
        }
    }
}

/// One track's music summary, for the library's columns and filters.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct TrackMusicSummary {
    pub track_id: TrackId,
    pub summary: MusicSummary,
}

/// Summaries of every track with a current music map (Apple Music Understanding
/// on macOS 27+, or Overtone's cross-platform `rten` models elsewhere).
#[tauri::command(async)]
pub fn music_summaries(state: State<'_, AppState>) -> Result<Vec<TrackMusicSummary>, CommandError> {
    state.with_library(|library| {
        let mut summaries = library.music_summaries(music_map::MAP_VERSION)?;
        summaries.extend(library.music_summaries(music_map::LOCAL_MAP_VERSION)?);
        Ok(summaries
            .into_iter()
            .map(|(track_id, summary)| TrackMusicSummary { track_id, summary })
            .collect())
    })
}

/// Maps `track_ids`, or every track without a current map for `None`, using
/// Apple Music Understanding when available or Overtone's cross-platform
/// `rten` models (`Beat This!` + `umxhq` + `yamnet.onnx`) elsewhere. Shares
/// the job slot with audits, so `cancel_audit` stops it after the tracks in
/// flight.
#[tauri::command]
pub async fn map_music<R: Runtime>(
    app: AppHandle<R>,
    track_ids: Option<Vec<TrackId>>,
    on_progress: Channel<MusicPassProgress>,
) -> Result<MusicPassReport, CommandError> {
    let state = app.state::<AppState>();
    let apple_ready = features(&state, false).music_understanding.state == AppleFeatureState::Ready;
    let slot = state.start_job("a music analysis")?;
    let library_path = state.library_path().to_path_buf();
    let beats = state.beat_dirs();
    tauri::async_runtime::spawn_blocking(move || {
        run_music_pass(
            &library_path,
            track_ids,
            beats,
            apple_ready,
            slot.cancel_flag(),
            &|progress| {
                let _ = on_progress.send(progress);
            },
        )
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Runs a music pass on its own library connection.
pub fn run_music_pass(
    library_path: &Path,
    ids: Option<Vec<TrackId>>,
    beats: BeatDirs,
    apple_ready: bool,
    cancel: Arc<AtomicBool>,
    on_progress: &(dyn Fn(MusicPassProgress) + Sync),
) -> Result<MusicPassReport, CommandError> {
    let mut library = Library::open(library_path).map_err(CoreError::from)?;
    let model_dir = beats.models.clone();
    let options = MusicPassOptions {
        cancel: Some(cancel),
        beats: Some(beats),
        ..MusicPassOptions::default()
    };
    let report = if apple_ready {
        music_pass::map_tracks(&mut library, ids.as_deref(), &options, on_progress)?
    } else {
        music_pass::map_tracks_local(
            &mut library,
            ids.as_deref(),
            &options,
            &model_dir,
            on_progress,
        )?
    };
    if let Some(reason) = &report.stopped {
        log::warn!("Music map pass stopped early: {reason}");
    }
    for failure in &report.failed {
        log::warn!(
            "Music map couldn't analyze track {}: {}",
            failure.track_id.0,
            failure.message
        );
    }
    for failure in &report.grid_failed {
        log::warn!(
            "Beat This! couldn't analyze track {}: {}",
            failure.track_id.0,
            failure.message
        );
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use overtone_core::apple::{AppleFeature, AppleFeatureState, AppleFeatures};
    use overtone_core::library::ScannedTrack;
    use tempfile::TempDir;

    use super::*;
    use crate::state::tests::state_in;

    fn sample_map(bpm: f32) -> MusicMap {
        MusicMap {
            duration_sec: 180.0,
            bpm: Some(bpm),
            beats: (0..32).map(|i| i as f32 * 0.5).collect(),
            bars: (0..8).map(|i| i as f32 * 2.0).collect(),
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

    fn apple_ready_features() -> AppleFeatures {
        AppleFeatures {
            music_understanding: AppleFeature {
                state: AppleFeatureState::Ready,
                message: None,
            },
            ..AppleFeatures::unsupported()
        }
    }

    #[test]
    fn reanalyzes_local_map_with_music_understanding_and_replaces_it() {
        let dir = TempDir::new().expect("tempdir");
        let state = state_in(&dir);
        state.set_apple_features(apple_ready_features());

        let id = state
            .with_library(|library| {
                let (id, _) = library.upsert_scanned(&ScannedTrack {
                    path: dir.path().join("track.flac").display().to_string(),
                    audio_hash: Some("hash-1".into()),
                    ..ScannedTrack::default()
                })?;
                music_map::save_with_version(
                    library,
                    id,
                    music_map::LOCAL_MAP_VERSION,
                    Some((&sample_map(87.0), "local")),
                    Some("hash-1"),
                )?;
                Ok(id)
            })
            .expect("seed");

        let calls = AtomicUsize::new(0);
        let upgraded = music_map_for_with(&state, id, &|_| {}, |_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some((sample_map(174.0), "27A1".into())))
        })
        .expect("upgrade");

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(upgraded.as_ref().and_then(|m| m.bpm), Some(174.0));
        assert_eq!(state.take_changed_music_maps(), vec![id]);

        let stored = state
            .with_library(|library| Ok(library.music_map(id)?))
            .expect("stored")
            .expect("row");
        assert_eq!(stored.algorithm, music_map::ALGORITHM);
        assert_eq!(stored.version, music_map::DERIVE_VERSION);

        // A second call sees the current Music Understanding map and skips reanalysis.
        let cached = music_map_for_with(&state, id, &|_| {}, |_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some((sample_map(120.0), "27A1".into())))
        })
        .expect("cached");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(cached.as_ref().and_then(|m| m.bpm), Some(174.0));
    }

    #[test]
    fn keeps_local_map_when_music_understanding_fails_and_skips_retry_after_empty_result() {
        let dir = TempDir::new().expect("tempdir");
        let state = state_in(&dir);
        state.set_apple_features(apple_ready_features());

        let (failing_id, empty_id) = state
            .with_library(|library| {
                let (failing_id, _) = library.upsert_scanned(&ScannedTrack {
                    path: dir.path().join("a.flac").display().to_string(),
                    audio_hash: Some("hash-a".into()),
                    ..ScannedTrack::default()
                })?;
                music_map::save_with_version(
                    library,
                    failing_id,
                    music_map::LOCAL_MAP_VERSION,
                    Some((&sample_map(126.0), "local")),
                    Some("hash-a"),
                )?;
                let (empty_id, _) = library.upsert_scanned(&ScannedTrack {
                    path: dir.path().join("b.flac").display().to_string(),
                    audio_hash: Some("hash-b".into()),
                    ..ScannedTrack::default()
                })?;
                Ok((failing_id, empty_id))
            })
            .expect("seed");

        // On error, keep the local map in the database and return it as fallback.
        let fallback = music_map_for_with(&state, failing_id, &|_| {}, |_, _| {
            Err("helper crashed".into())
        })
        .expect("fallback");
        assert_eq!(fallback.as_ref().and_then(|m| m.bpm), Some(126.0));
        let stored = state
            .with_library(|library| Ok(library.music_map(failing_id)?))
            .expect("stored")
            .expect("row");
        assert_eq!(stored.algorithm, music_map::LOCAL_ALGORITHM);

        // When Music Understanding succeeds with None, record it so later plays don't re-run.
        let calls = AtomicUsize::new(0);
        let first = music_map_for_with(&state, empty_id, &|_| {}, |_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        })
        .expect("first");
        assert!(first.is_none());
        let second = music_map_for_with(&state, empty_id, &|_| {}, |_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some((sample_map(128.0), "27A1".into())))
        })
        .expect("second");
        assert!(second.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
