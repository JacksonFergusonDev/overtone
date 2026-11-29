//! Native Rust audio playback, real-time visualizer frame, and Beat This!
//! structural analysis commands.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use overtone_audio::analysis::beats::{analyze_beat_structure, is_model_result};
use overtone_core::model::{BeatStructure, PlaybackState, TrackId};
use tauri::State;
use tauri::ipc::Response;

use super::join_error;
use crate::error::CommandError;
use crate::state::AppState;

/// Loads a library track into the native Rust audio engine and optionally starts playback.
#[tauri::command]
pub async fn player_load(
    state: State<'_, AppState>,
    track_id: TrackId,
    autoplay: bool,
) -> Result<PlaybackState, CommandError> {
    let (path, duration_sec) = state.with_library(|library| {
        let track = library.track(track_id)?;
        let duration = track
            .properties
            .duration_ms
            .map_or(0.0, |ms| (ms as f64) / 1000.0);
        Ok((PathBuf::from(track.path), duration))
    })?;
    let player = Arc::clone(state.player());
    tauri::async_runtime::spawn_blocking(move || player.load(path, autoplay, duration_sec))
        .await
        .map_err(|err| join_error(&err))
}

#[tauri::command]
pub async fn player_play(state: State<'_, AppState>) -> Result<PlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    tauri::async_runtime::spawn_blocking(move || player.play())
        .await
        .map_err(|err| join_error(&err))
}

#[tauri::command]
pub async fn player_pause(state: State<'_, AppState>) -> Result<PlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    tauri::async_runtime::spawn_blocking(move || player.pause())
        .await
        .map_err(|err| join_error(&err))
}

#[tauri::command]
pub async fn player_seek(
    state: State<'_, AppState>,
    seconds: f64,
) -> Result<PlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    tauri::async_runtime::spawn_blocking(move || player.seek(seconds))
        .await
        .map_err(|err| join_error(&err))
}

#[tauri::command]
pub fn player_set_volume(state: State<'_, AppState>, volume: f32) -> PlaybackState {
    state.player().set_volume(volume);
    state.player().state()
}

#[tauri::command]
pub fn player_state(state: State<'_, AppState>) -> PlaybackState {
    state.player().state()
}

/// Returns the latest binary NEON-FFT visualizer frame (`1096` bytes of little-endian `f32`s)
/// straight as an `ArrayBuffer` over `ipc://localhost` with zero JSON overhead.
#[tauri::command]
pub fn visualizer_frame(state: State<'_, AppState>) -> Response {
    Response::new(state.player().visualizer_frame())
}

/// Runs `Beat This!` beat/downbeat detection + hybrid DSP structural segmentation
/// on `track_id`, caching the result on disk so revisiting a track is instant.
#[tauri::command]
pub async fn analyze_track_beats(
    state: State<'_, AppState>,
    track_id: TrackId,
) -> Result<BeatStructure, CommandError> {
    let (path, audio_hash) = state.with_library(|library| {
        let track = library.track(track_id)?;
        Ok((PathBuf::from(track.path), track.audio_hash))
    })?;

    let model_dir = state.model_dir().to_path_buf();
    let beats_dir = state.beats_dir().to_path_buf();
    let cache_key = audio_hash.unwrap_or_else(|| format!("track_{}", track_id.0));
    let cache_path = beats_dir.join(format!("{cache_key}.json"));

    tauri::async_runtime::spawn_blocking(move || {
        // A DSP placeholder grid (models unavailable, e.g. offline) is never
        // reused or cached, so the track gets real beats once they load.
        if let Ok(raw) = fs::read_to_string(&cache_path)
            && let Ok(cached) = serde_json::from_str::<BeatStructure>(&raw)
            && is_model_result(&cached)
        {
            return Ok(cached);
        }

        let result = analyze_beat_structure(&path, &model_dir)
            .map_err(|err| CommandError::internal(err.to_string()))?;

        if is_model_result(&result)
            && fs::create_dir_all(&beats_dir).is_ok()
            && let Ok(json) = serde_json::to_string(&result)
        {
            let tmp = cache_path.with_extension("json.part");
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::rename(&tmp, &cache_path);
            }
        }
        Ok(result)
    })
    .await
    .map_err(|err| join_error(&err))?
}
