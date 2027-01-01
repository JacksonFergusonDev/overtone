//! Play history imported from Serato, and what it says. Desktop only: the
//! history stays on the computer that imported it.
//!
//! Read commands reuse a cached [`History`] snapshot validated against SQLite's
//! `PRAGMA data_version`, so repeated queries skip reloading and track matching
//! while any write to the library invalidates the cache automatically.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use overtone_core::CoreError;
use overtone_core::library::Library;
use overtone_core::model::{TrackId, now_millis};
use overtone_core::play_history::{
    self, DEFINITIONS, Definition, History, HistoryComparison, HistoryDecision,
    HistoryImportReport, HistoryLogRow, HistoryQuery, HistorySources, HistoryTable,
    PlayHistoryReport, ReconciliationPage, ReconciliationQuery, SetHistory, SetLabel, TrackHistory,
};
use tauri::State;

use super::join_error;
use crate::error::CommandError;
use crate::state::{AppState, HistoryCache};

/// Runs read-only `work` off the main thread with a cached [`History`].
async fn with_history<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce(&History) -> Result<T, CoreError> + Send + 'static,
) -> Result<T, CommandError> {
    let path = state.library_path().to_path_buf();
    let cache = Arc::clone(state.history_cache());
    tauri::async_runtime::spawn_blocking(move || {
        let history = HistoryCache::load(&cache, &path)?;
        Ok(work(&history)?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Runs mutating `work` off the main thread with a writable library connection
/// and the current [`History`].
async fn with_history_write<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce(&Library, &History) -> Result<T, CoreError> + Send + 'static,
) -> Result<T, CommandError> {
    let path = state.library_path().to_path_buf();
    let cache = Arc::clone(state.history_cache());
    tauri::async_runtime::spawn_blocking(move || {
        let history = HistoryCache::load(&cache, &path)?;
        let library = Library::open_for_backup_work(&path).map_err(CoreError::from)?;
        Ok(work(&library, &history)?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Imports play history from Serato's default locations, which are only
/// read. With `refresh`, only from places imported before that have changed.
#[tauri::command]
pub async fn import_play_history(
    state: State<'_, AppState>,
    refresh: bool,
) -> Result<HistoryImportReport, CommandError> {
    let path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&path).map_err(CoreError::from)?;
        let sources = HistorySources::default_locations()?;
        let import = if refresh {
            play_history::refresh
        } else {
            play_history::import
        };
        Ok(import(&library, &sources, now_millis())?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn play_history_report(
    state: State<'_, AppState>,
    query: HistoryQuery,
) -> Result<PlayHistoryReport, CommandError> {
    with_history(&state, move |history| history.report(&query)).await
}

#[tauri::command]
pub async fn play_history_reconciliation(
    state: State<'_, AppState>,
    query: ReconciliationQuery,
) -> Result<ReconciliationPage, CommandError> {
    with_history(&state, move |history| Ok(history.reconciliation(&query))).await
}

#[tauri::command]
pub async fn decide_play_history_match(
    state: State<'_, AppState>,
    entry_id: i64,
    track_id: TrackId,
    decision: HistoryDecision,
) -> Result<(), CommandError> {
    with_history_write(&state, move |library, history| {
        history.set_reconciliation_decision(library, entry_id, track_id, decision)
    })
    .await
}

/// One track's plays, or null when it has none in the query.
#[tauri::command]
pub async fn play_history_track(
    state: State<'_, AppState>,
    query: HistoryQuery,
    key: String,
) -> Result<Option<TrackHistory>, CommandError> {
    with_history(&state, move |history| history.track(&query, &key)).await
}

#[tauri::command]
pub async fn play_history_set(
    state: State<'_, AppState>,
    query: HistoryQuery,
    id: i64,
) -> Result<Option<SetHistory>, CommandError> {
    with_history(&state, move |history| history.set(&query, id)).await
}

#[tauri::command]
pub async fn play_history_log(
    state: State<'_, AppState>,
    query: HistoryQuery,
) -> Result<Vec<HistoryLogRow>, CommandError> {
    with_history(&state, move |history| history.log(&query)).await
}

#[tauri::command]
pub async fn compare_play_history(
    state: State<'_, AppState>,
    a: HistoryQuery,
    b: HistoryQuery,
) -> Result<HistoryComparison, CommandError> {
    with_history(&state, move |history| history.compare(&a, &b)).await
}

#[tauri::command]
pub async fn label_play_history_set(
    state: State<'_, AppState>,
    query: HistoryQuery,
    id: i64,
    label: Option<SetLabel>,
) -> Result<(), CommandError> {
    with_history_write(&state, move |library, history| {
        play_history::label_set(library, history, &query, id, label)
    })
    .await
}

/// Writes one table as CSV, or the whole report as JSON when `table` is null,
/// to a file the DJ chose.
#[tauri::command]
pub async fn export_play_history(
    state: State<'_, AppState>,
    query: HistoryQuery,
    table: Option<HistoryTable>,
    path: String,
) -> Result<(), CommandError> {
    with_history(&state, move |history| {
        let text = match table {
            Some(table) => history.csv(&query, table)?,
            None => serde_json::to_string_pretty(&history.report(&query)?)
                .map_err(|err| CoreError::PlayHistory(err.to_string()))?,
        };
        overtone_core::fs::write_atomic(Path::new(&path), text.as_bytes())?;
        Ok(())
    })
    .await
}

/// Paths of the tracks' embedded covers, null for a track without one. The
/// first look at a file extracts its cover into the cache.
#[tauri::command]
pub async fn play_history_covers(
    state: State<'_, AppState>,
    track_ids: Vec<TrackId>,
) -> Result<Vec<Option<PathBuf>>, CommandError> {
    let library = state.library_path().to_path_buf();
    let cache = state.now_playing_dir().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&library).map_err(CoreError::from)?;
        track_ids
            .into_iter()
            .map(|id| {
                let track = library.track(id).map_err(CoreError::from)?;
                Ok(super::sets::cover(&cache, Path::new(&track.path)))
            })
            .collect()
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// What every statistic means.
#[tauri::command]
pub fn play_history_definitions() -> &'static [Definition] {
    DEFINITIONS
}
