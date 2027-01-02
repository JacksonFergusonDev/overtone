//! Names the song playing in a DJ set.

use overtone_core::dj_sets;
use overtone_core::identify::{self, IdentifiedSong, IdentifyProvider};
use overtone_core::library::Library;
use tauri::State;

use super::join_error;
use crate::error::CommandError;
use crate::state::AppState;

/// The service songs are identified with, or `None` while it's off.
#[tauri::command(async)]
pub fn identify_provider(
    state: State<'_, AppState>,
) -> Result<Option<IdentifyProvider>, CommandError> {
    state.with_library(|library| identify::chosen_provider(library))
}

#[tauri::command(async)]
pub fn set_identify_provider(
    state: State<'_, AppState>,
    provider: Option<IdentifyProvider>,
) -> Result<(), CommandError> {
    state.with_library(|library| identify::choose_provider(library, provider))
}

/// Names the song at `position_sec` of a set. `None` when the service
/// doesn't know it.
#[tauri::command]
pub async fn identify_set_song(
    state: State<'_, AppState>,
    path: String,
    position_sec: f64,
) -> Result<Option<IdentifiedSong>, CommandError> {
    let job = state.begin_identify()?;
    let database = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        let library = Library::open(&database)?;
        let source = dj_sets::set_path(&library.set_folders()?, &path)?;
        Ok(identify::identify_song(&library, &source, position_sec)?)
    })
    .await
    .map_err(|err| join_error(&err))?
}
