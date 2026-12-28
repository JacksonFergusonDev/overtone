//! Standalone quality check commands (files, folders, and `.zip`/`.7z`
//! archives) without importing into Overtone's library.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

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

/// Start of the names of the folders that archives are extracted into.
const EXTRACT_PREFIX: &str = "overtone-check-";
const EXTRACT_LOCK: &str = "in-use";

/// A folder with this check's extracted archives, deleted when dropped. An app
/// that crashed leaves it behind, so it also holds a file that stays locked
/// while the app runs, which tells [`remove_abandoned_extracts`] to leave it.
pub struct ExtractDir {
    // Dropped first: Windows can't delete a file that is open.
    _in_use: std::fs::File,
    dir: tempfile::TempDir,
}

impl ExtractDir {
    fn create_in(parent: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(parent)?;
        let dir = tempfile::Builder::new()
            .prefix(EXTRACT_PREFIX)
            .tempdir_in(parent)?;
        std::fs::create_dir(dir.path().join("files"))?;
        let in_use = std::fs::File::create(dir.path().join(EXTRACT_LOCK))?;
        in_use.try_lock()?;
        Ok(Self {
            _in_use: in_use,
            dir,
        })
    }

    fn files(&self) -> PathBuf {
        self.dir.path().join("files")
    }
}

/// Where extracted archives go.
fn extract_parent(files_dir: &Path) -> PathBuf {
    // Before Android 13, apps have no `TMPDIR`, and the default temp folder
    // isn't writable.
    if cfg!(target_os = "android") {
        files_dir.to_path_buf()
    } else {
        std::env::temp_dir()
    }
}

/// How old an extraction folder must be to count as abandoned. A new one isn't
/// locked for its first moments.
const EXTRACT_MIN_AGE: Duration = Duration::from_mins(10);

/// Deletes what checks extracted before a crash, unless a running app still
/// uses it.
fn remove_abandoned_extracts(parent: &Path, min_age: Duration) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_string_lossy()
            .starts_with(EXTRACT_PREFIX)
            && entry.file_type().is_ok_and(|kind| kind.is_dir());
        let old = || {
            entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= min_age))
        };
        if !ours || !old() {
            continue;
        }
        let Ok(in_use) = std::fs::File::open(entry.path().join(EXTRACT_LOCK)) else {
            continue;
        };
        if in_use.try_lock().is_ok() {
            drop(in_use);
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Starts deleting what earlier runs left behind, off the main thread.
pub fn clean_up_at_start(state: &AppState) {
    let parent = extract_parent(state.check_files_dir());
    std::thread::spawn(move || remove_abandoned_extracts(&parent, EXTRACT_MIN_AGE));
}

/// Deletes the session's extracted files. The app exits without dropping its
/// state, so nothing else would.
pub fn clean_up_at_exit(state: &AppState) {
    if let Ok(mut session) = state.check_session().lock() {
        session.clear();
    }
}

/// The folders directly inside `files_dir` that hold any of `inputs`, which are
/// copies staged by Android's file picker. Other inputs are the user's files.
fn picked_dirs(files_dir: &Path, inputs: &[PathBuf]) -> Vec<PathBuf> {
    let dirs: BTreeSet<PathBuf> = inputs
        .iter()
        .filter_map(|input| {
            let mut parts = input.strip_prefix(files_dir).ok()?.components();
            let Some(Component::Normal(pick)) = parts.next() else {
                return None;
            };
            let mut rest = parts.peekable();
            rest.peek()?;
            rest.all(|part| matches!(part, Component::Normal(_)))
                .then(|| files_dir.join(pick))
        })
        .collect();
    dirs.into_iter().collect()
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

    let input_paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();

    // Clear any previous session's files and cached spectrograms.
    if let Ok(mut session) = state.check_session().lock() {
        let picked = picked_dirs(state.check_files_dir(), &input_paths);
        // Checking the same copies again must not delete them.
        session.picked_dirs.retain(|dir| !picked.contains(dir));
        session.clear();
        session.picked_dirs = picked;
    }
    remove_check_spectrograms(&spec_dir);

    let temp_dir = ExtractDir::create_in(&extract_parent(state.check_files_dir()))
        .map_err(|err| CommandError::io(format!("couldn't create temp folder: {err}")))?;
    let extract_path = temp_dir.files();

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
    #[cfg(target_os = "linux")]
    let result = crate::linux_desktop::reveal(Path::new(&item.source_path));
    #[cfg(not(target_os = "linux"))]
    let result = tauri_plugin_opener::reveal_item_in_dir(&item.source_path);
    result.map_err(|err| CommandError::io(format!("couldn't reveal {}: {err}", item.source_path)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::CheckSession;
    use tempfile::TempDir;

    #[test]
    fn finds_only_picked_copies() {
        let root = Path::new("/cache/check-files");
        let inputs = [
            "/cache/check-files/pick-1/0000/a.wav",
            "/cache/check-files/pick-1/0001/b.wav",
            "/cache/check-files/pick-2/0000/c.7z",
            "/cache/check-files",
            "/cache/check-files/loose.wav",
            "/cache/check-files/../library.sqlite",
            "/cache/check-files/pick-3/../../library.sqlite",
            "/storage/emulated/0/Music/d.wav",
        ]
        .map(PathBuf::from);
        assert_eq!(
            picked_dirs(root, &inputs),
            [root.join("pick-1"), root.join("pick-2")]
        );
    }

    #[test]
    fn only_folders_no_running_app_uses_are_cleaned_up() {
        let temp = TempDir::new().unwrap();
        let running = ExtractDir::create_in(temp.path()).unwrap();
        std::fs::write(running.files().join("a.wav"), b"audio").unwrap();
        let crashed = temp.path().join("overtone-check-crashed");
        std::fs::create_dir_all(crashed.join("files")).unwrap();
        std::fs::write(crashed.join(EXTRACT_LOCK), b"").unwrap();
        let other = temp.path().join("someone-elses");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join(EXTRACT_LOCK), b"").unwrap();

        remove_abandoned_extracts(temp.path(), Duration::from_hours(1));
        assert!(crashed.exists(), "too new to tell");
        remove_abandoned_extracts(temp.path(), Duration::ZERO);
        assert!(!crashed.exists());
        assert!(other.exists());
        assert!(running.files().join("a.wav").exists());

        let path = running.files();
        let mut session = CheckSession {
            extract_dir: Some(running),
            ..CheckSession::default()
        };
        session.clear();
        assert!(!path.exists());
    }

    #[test]
    fn clearing_a_session_deletes_its_picked_copies() {
        let cache = TempDir::new().unwrap();
        let pick = cache.path().join("pick-1");
        let other = cache.path().join("pick-2");
        std::fs::create_dir_all(pick.join("0000")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(pick.join("0000/a.wav"), b"audio").unwrap();

        let mut session = CheckSession {
            picked_dirs: vec![pick.clone()],
            ..CheckSession::default()
        };
        session.clear();
        assert!(!pick.exists());
        assert!(other.exists());
        assert!(session.picked_dirs.is_empty());
    }
}
