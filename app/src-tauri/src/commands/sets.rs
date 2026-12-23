use std::path::{Path, PathBuf};
use std::sync::Arc;

use overtone_audio::tags::{read_cover_art, read_metadata};
use overtone_core::dj_sets::{self, SetCatalog};
use overtone_core::library::Library;
use overtone_core::model::{SetAnalysis, TrackId};
use tauri::State;

use super::{join_error, player::LoadedTrack};
use crate::error::CommandError;
use crate::media::{NowPlayingTrack, cache_artwork};
use crate::state::AppState;

#[tauri::command]
pub async fn set_catalog(state: State<'_, AppState>) -> Result<SetCatalog, CommandError> {
    let database = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || Ok(dj_sets::catalog(&Library::open(&database)?)?))
        .await
        .map_err(|err| join_error(&err))?
}

#[tauri::command(async)]
pub fn set_add_folder(state: State<'_, AppState>, path: String) -> Result<(), CommandError> {
    state.with_library(|library| dj_sets::add_folder(library, Path::new(&path)))
}

#[tauri::command(async)]
pub fn set_remove_folder(state: State<'_, AppState>, path: String) -> Result<(), CommandError> {
    state.with_library(|library| dj_sets::remove_folder(library, &path))
}

#[tauri::command]
pub async fn set_analysis(
    state: State<'_, AppState>,
    path: String,
    prepare_only: Option<bool>,
) -> Result<Option<SetAnalysis>, CommandError> {
    let database = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let analysis = dj_sets::analysis(&Library::open(&database)?, &path)?;
        Ok((!prepare_only.unwrap_or(false)).then_some(analysis))
    })
    .await
    .map_err(|err| join_error(&err))?
}

fn source(state: &AppState, path: &str) -> Result<PathBuf, CommandError> {
    state.with_library(|library| dj_sets::set_path(&library.set_folders()?, path))
}

/// Keep set covers separate from the transient now-playing track thumbnail.
fn cover(cache: &Path, path: &Path) -> Option<PathBuf> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    dj_sets::revision_key(path).ok()?.hash(&mut hash);
    let dir = cache.join("sets").join(format!("{:016x}", hash.finish()));
    if let Ok(mut entries) = dir.read_dir()
        && let Some(entry) = entries.find_map(|entry| {
            entry
                .ok()
                .filter(|e| e.path().extension().is_some_and(|ext| ext != "part"))
        })
    {
        return Some(entry.path());
    }
    read_cover_art(path).and_then(|bytes| cache_artwork(&dir, TrackId(0), &bytes))
}

#[tauri::command(async)]
pub fn set_artwork(
    state: State<'_, AppState>,
    path: String,
) -> Result<Option<PathBuf>, CommandError> {
    let source = source(&state, &path)?;
    Ok(cover(state.now_playing_dir(), &source))
}

#[tauri::command]
pub async fn set_play(
    state: State<'_, AppState>,
    path: String,
    start_sec: f64,
) -> Result<LoadedTrack, CommandError> {
    let source = source(&state, &path)?;
    state.next_double_prepare_gen();
    let player = Arc::clone(state.player());
    let cache = state.now_playing_dir().to_path_buf();
    let (playback, track) = tauri::async_runtime::spawn_blocking(move || {
        let metadata = read_metadata(&source).unwrap_or_default();
        let duration = metadata
            .properties
            .duration_ms
            .map_or(0.0, |ms| ms as f64 / 1000.0);
        let target = if start_sec.is_finite()
            && start_sec > 0.0
            && (duration <= 0.0 || start_sec < duration)
        {
            start_sec
        } else {
            0.0
        };
        let playback = player.load_at(source.clone(), true, duration, target);
        let track = NowPlayingTrack {
            id: TrackId(0),
            title: metadata.tags.title.unwrap_or_else(|| {
                source
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }),
            artist: metadata.tags.artist,
            album: metadata.tags.album,
            artwork: cover(&cache, &source),
        };
        (playback, track)
    })
    .await
    .map_err(|err| join_error(&err))?;
    let artwork = track.artwork.clone();
    state.media().set_track(track, &playback);
    Ok(LoadedTrack { playback, artwork })
}
