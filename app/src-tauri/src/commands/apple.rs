//! Which Apple on-device features this Mac can use (`overtone-apple`).
//!
//! The probe can take a few seconds the first time after an OS or app
//! update, so it runs off the main thread, and its answer is kept for the
//! rest of the session. The webview hides every Apple feature until it
//! answers, and only shows ones that are `ready`.

use std::path::PathBuf;

use overtone_core::apple::{self, AppleFeatureState, AppleFeatures, MusicAnalyzer};
use overtone_core::model::{MusicMap, TrackId};
use overtone_core::music_map;
use tauri::{AppHandle, Manager, Runtime, State};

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
) -> Result<Option<MusicMap>, CommandError> {
    tauri::async_runtime::spawn_blocking(move || music_map_for(&app.state::<AppState>(), track_id))
        .await
        .map_err(|err| join_error(&err))?
}

/// The stored map, or a new analysis when Music Understanding is ready.
/// Blocks for the analysis; call it off the main thread. Analysis failures
/// are logged and give `None`, since the map only adds to what the app
/// already shows.
pub(crate) fn music_map_for(
    state: &AppState,
    track_id: TrackId,
) -> Result<Option<MusicMap>, CommandError> {
    let (path, audio_hash, stored) = state.with_library(|library| {
        let track = library.track(track_id)?;
        let stored = music_map::load(library, track_id, track.audio_hash.as_deref())?;
        Ok((PathBuf::from(track.path), track.audio_hash, stored))
    })?;
    if stored.is_some() {
        return Ok(stored);
    }
    if features(state, false).music_understanding.state != AppleFeatureState::Ready {
        return Ok(None);
    }
    let mut analyzer = state
        .music_analyzer()
        .lock()
        .map_err(|_| CommandError::internal("music analyzer lock poisoned"))?;
    // Another request may have analyzed it while this one waited.
    let stored =
        state.with_library(|library| music_map::load(library, track_id, audio_hash.as_deref()))?;
    if stored.is_some() {
        return Ok(stored);
    }
    if analyzer.is_none() {
        match MusicAnalyzer::start() {
            Ok(started) => *analyzer = Some(started),
            Err(err) => {
                log::warn!("Music Understanding helper didn't start: {err}");
                return Ok(None);
            }
        }
    }
    let Some(running) = analyzer.as_mut() else {
        return Ok(None);
    };
    match music_map::analyze(running, &path) {
        Ok(Some((map, os_build))) => {
            let stored = music_map::to_stored(&map, &os_build, audio_hash.as_deref());
            state.with_library(|library| Ok(library.save_music_map(track_id, &stored)?))?;
            Ok(Some(map))
        }
        Ok(None) => Ok(None),
        Err(err) => {
            log::warn!(
                "Music Understanding couldn't analyze {}: {err}",
                path.display()
            );
            // A failed request may have left the helper in a bad state;
            // start a fresh one next time.
            *analyzer = None;
            Ok(None)
        }
    }
}
