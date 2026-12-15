//! Standalone quality check commands (files, folders, and `.zip`/`.7z`/`.rar`
//! archives) without importing into Overtone's library.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use overtone_audio::analysis::SpectrogramOptions;
use overtone_core::audit;
use overtone_core::check::{self, CheckOptions, CheckProgress, CheckReport, CheckedSessionItem};
use overtone_core::model::{PlaybackState, TrackForensics, TrackId};
use tauri::State;
use tauri::ipc::Channel;

use super::join_error;
use crate::error::CommandError;
use crate::ipc::{SpectrogramImage, WaveformPeaks};
use crate::media::NowPlayingTrack;
use crate::state::AppState;

const CHECK_SPECTROGRAM_WIDTH: u32 = 3200;
const CHECK_SPECTROGRAM_HEIGHT: u32 = 1024;

fn check_spectrogram_dir(state: &AppState) -> PathBuf {
    state.spectrogram_dir().join("check")
}

fn remove_check_spectrograms(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

fn session_item(state: &AppState, item_id: u32) -> Result<(u64, CheckedSessionItem), CommandError> {
    let session = state
        .check_session()
        .lock()
        .map_err(|_| CommandError::internal("check session lock poisoned"))?;
    let item =
        session.items.get(&item_id).cloned().ok_or_else(|| {
            CommandError::internal("checked file is no longer in the active session")
        })?;
    Ok((session.generation, item))
}

#[tauri::command]
pub async fn check_paths(
    state: State<'_, AppState>,
    paths: Vec<String>,
    on_progress: Channel<CheckProgress>,
) -> Result<CheckReport, CommandError> {
    let slot = state.start_check()?;
    let spec_dir = check_spectrogram_dir(&state);

    // Clear any previous session's extracted files and cached spectrograms.
    if let Ok(mut session) = state.check_session().lock() {
        session.clear();
    }
    remove_check_spectrograms(&spec_dir);

    let temp_dir = tempfile::tempdir()
        .map_err(|err| CommandError::io(format!("couldn't create temp folder: {err}")))?;
    let extract_path = temp_dir.path().to_path_buf();
    let input_paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();

    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let cancel = slot.cancel_flag();
        let options = CheckOptions {
            cancel: Some(cancel),
            extract_dir: Some(extract_path),
            ..CheckOptions::default()
        };
        // `slot` lives until the check finishes, then frees the check slot.
        let _guard = slot;
        check::check_paths_with(&input_paths, &options, &|progress| {
            let _ = on_progress.send(progress);
        })
    })
    .await
    .map_err(|err| join_error(&err))??;

    if let Ok(mut session) = state.check_session().lock() {
        session.extract_dir = Some(temp_dir);
        session.items = outcome
            .session_items
            .into_iter()
            .map(|item| (item.id, item))
            .collect();
    }

    Ok(outcome.report)
}

#[tauri::command]
pub fn cancel_check(state: State<'_, AppState>) {
    state.cancel_check();
}

#[tauri::command]
pub fn clear_check(state: State<'_, AppState>) {
    state.cancel_check();
    if let Ok(mut session) = state.check_session().lock() {
        session.clear();
    }
    remove_check_spectrograms(&check_spectrogram_dir(&state));
}

#[tauri::command]
pub async fn check_render_spectrogram(
    state: State<'_, AppState>,
    item_id: u32,
    log: bool,
) -> Result<SpectrogramImage, CommandError> {
    let (generation, item) = session_item(&state, item_id)?;
    let cache_dir = check_spectrogram_dir(&state);

    tauri::async_runtime::spawn_blocking(move || {
        std::fs::create_dir_all(&cache_dir).map_err(|err| {
            CommandError::io(format!("couldn't create the spectrogram cache: {err}"))
        })?;
        let axis = if log { "log" } else { "lin" };
        let png = cache_dir.join(format!("g{generation}-{item_id}-{axis}.png"));
        if !png.exists() {
            let partial = png.with_extension("partial.png");
            let mut options = SpectrogramOptions::new(partial.clone());
            options.width = CHECK_SPECTROGRAM_WIDTH;
            options.height = CHECK_SPECTROGRAM_HEIGHT;
            options.log_frequency = log;
            audit::render_spectrogram(&item.readable_path, &options)?;
            std::fs::rename(&partial, &png)
                .map_err(|err| CommandError::io(format!("couldn't save the spectrogram: {err}")))?;
        }
        Ok(SpectrogramImage {
            path: png.display().to_string(),
            report: item.report,
            log_frequency: log,
        })
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn check_forensics(
    state: State<'_, AppState>,
    item_id: u32,
) -> Result<TrackForensics, CommandError> {
    let (_, item) = session_item(&state, item_id)?;
    let include_model = item.report.model.is_some() || item.report.verdict.needs_review();
    tauri::async_runtime::spawn_blocking(move || {
        Ok(audit::track_forensics(&item.readable_path, include_model)?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command(async)]
pub fn check_waveform(
    state: State<'_, AppState>,
    item_id: u32,
) -> Result<Option<WaveformPeaks>, CommandError> {
    let (_, item) = session_item(&state, item_id)?;
    Ok(item.waveform.map(|w| WaveformPeaks { buckets: w.buckets }))
}

#[tauri::command]
pub async fn check_play(
    state: State<'_, AppState>,
    item_id: u32,
    autoplay: bool,
) -> Result<PlaybackState, CommandError> {
    let (_, item) = session_item(&state, item_id)?;
    let duration_sec = item.duration_ms.map_or(0.0, |ms| (ms as f64) / 1000.0);
    let readable = item.readable_path.clone();
    let title = item.display_path.clone();
    let subtitle = item
        .archive_entry
        .as_deref()
        .map(|_| "Archive check".to_owned())
        .or_else(|| Some("Quality check".to_owned()));

    state.next_double_prepare_gen();
    let player = Arc::clone(state.player());
    let playback =
        tauri::async_runtime::spawn_blocking(move || player.load(readable, autoplay, duration_sec))
            .await
            .map_err(|err| join_error(&err))?;

    let now_playing = NowPlayingTrack {
        id: TrackId(0),
        title,
        artist: subtitle,
        album: None,
        artwork: None,
    };
    state.media().set_track(now_playing, &playback);
    Ok(playback)
}

#[tauri::command]
pub fn check_reveal_file(state: State<'_, AppState>, item_id: u32) -> Result<(), CommandError> {
    let (_, item) = session_item(&state, item_id)?;
    tauri_plugin_opener::reveal_item_in_dir(&item.source_path)
        .map_err(|err| CommandError::io(format!("couldn't reveal {}: {err}", item.source_path)))
}
