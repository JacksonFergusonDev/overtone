//! Commands that place and steer the natively drawn visualizers, and that
//! keep the page's own on time.

use std::sync::Arc;

use overtone_core::model::{BeatStructure, MusicMap, TrackId};
use tauri::{AppHandle, Manager, Runtime, State, Webview};

use super::join_error;
use crate::error::CommandError;
use crate::ipc::{PagePace, StageArea};
use crate::state::AppState;

/// Says how much the page should draw of `visualizer`, given the seconds that
/// each of its latest frames took. `disturbed` means something other than the
/// GPU held them up, such as a resize.
#[tauri::command]
pub fn pace_visualizer<R: Runtime>(
    state: State<'_, AppState>,
    webview: Webview<R>,
    visualizer: String,
    frames: Vec<f32>,
    disturbed: bool,
) -> Result<PagePace, CommandError> {
    state
        .stage()
        .pace_page(&webview, visualizer, &frames, disturbed)
}

/// The visualizers this system draws natively. The page draws the rest.
#[tauri::command]
pub fn native_visualizers(state: State<'_, AppState>) -> Vec<String> {
    let names = state.stage().visualizers();
    names.iter().map(ToString::to_string).collect()
}

/// Shows `visualizer` behind the page at `area`, returning once it is up.
#[tauri::command]
pub async fn show_native_visualizer<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    visualizer: String,
    area: StageArea,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let player = Arc::clone(state.player());
        state.stage().show(&webview, &player, &visualizer, area)
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Builds `visualizer` ahead of time, so that showing it is instant.
#[tauri::command]
pub async fn prepare_native_visualizer<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    visualizer: String,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let player = Arc::clone(state.player());
        state.stage().prepare(&webview, &player, &visualizer)
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Follows the page when the visualizer's place in it changes.
#[tauri::command]
pub fn move_native_visualizer(
    state: State<'_, AppState>,
    area: StageArea,
) -> Result<(), CommandError> {
    state.stage().set_area(area)
}

#[tauri::command]
pub fn hide_native_visualizer(state: State<'_, AppState>) -> Result<(), CommandError> {
    state.stage().hide()
}

/// Morphs to the visualizer's next look.
#[tauri::command]
pub fn next_native_look(state: State<'_, AppState>) -> Result<(), CommandError> {
    state.stage().next_look()
}

/// The playing track's beats and sections, or none while they're unknown.
#[tauri::command]
pub fn set_native_beats(
    state: State<'_, AppState>,
    beats: Option<BeatStructure>,
) -> Result<(), CommandError> {
    state.stage().set_beats(beats)
}

/// The playing track, so that the native visualizers can follow its stored
/// music map, or none while it has none yet. Rust reads the map itself, so
/// the page never ships it over. The page says so again once an analysis
/// finishes.
#[tauri::command]
pub async fn set_native_music<R: Runtime>(
    app: AppHandle<R>,
    track_id: Option<TrackId>,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let map = match track_id {
            Some(id) => stored_music_map(&state, id)?,
            None => None,
        };
        state.stage().set_music(map)
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// The track's stored music map, from Music Understanding or Overtone's own
/// analysis. Never starts an analysis.
fn stored_music_map(state: &AppState, track_id: TrackId) -> Result<Option<MusicMap>, CommandError> {
    state.with_library(|library| {
        let hash = library.track(track_id)?.audio_hash;
        overtone_core::music_map::load_any(library, track_id, hash.as_deref())
    })
}
