//! Integrity checks, import checks and repairs, export copies, and
//! lossless conversion. All run in
//! the background job slot (one at a time; `cancel_audit` stops them).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use overtone_core::CoreError;
use overtone_core::convert::{self, ConvertOptions, ConvertProgress, ConvertReport};
use overtone_core::export::usb::{self, UsbPlan, UsbProfile, UsbReport, UsbSelection};
use overtone_core::export::{self, ExportOptions, ExportProgress, ExportReport, ExportSettings};
use overtone_core::fs::ProtectedRoots;
use overtone_core::import_check::{self, RepairReport};
use overtone_core::integrity::{self, IntegrityOptions, IntegrityProgress, IntegrityRunReport};
use overtone_core::library::Library;
use overtone_core::model::{AudioFormat, ImportCheck, TrackId};
use overtone_core::players::{self, Player, PlayerExportPlan, PlayerProfile};
use tauri::State;
use tauri::ipc::Channel;

use super::join_error;
use crate::error::CommandError;
use crate::state::AppState;

pub fn run_integrity(
    library_path: &Path,
    track_ids: Option<Vec<TrackId>>,
    cancel: Arc<AtomicBool>,
    on_progress: &(dyn Fn(IntegrityProgress) + Sync),
) -> Result<IntegrityRunReport, CommandError> {
    let mut library = Library::open(library_path).map_err(CoreError::from)?;
    let ids = match track_ids {
        Some(ids) => ids,
        None => library
            .tracks_needing_integrity_check()
            .map_err(CoreError::from)?,
    };
    let options = IntegrityOptions {
        cancel: Some(cancel),
        ..IntegrityOptions::default()
    };
    Ok(integrity::check_tracks(
        &mut library,
        &ids,
        &options,
        on_progress,
    )?)
}

/// WAV and AIFF tracks that are present, for "convert everything".
fn convertible_tracks(library: &Library) -> Result<Vec<TrackId>, CommandError> {
    Ok(library
        .tracks()?
        .into_iter()
        .filter(|t| {
            t.missing_since.is_none()
                && matches!(
                    t.properties.format,
                    Some(AudioFormat::Wav | AudioFormat::Aiff)
                )
        })
        .map(|t| t.id)
        .collect())
}

pub fn run_convert(
    library_path: &Path,
    track_ids: Option<Vec<TrackId>>,
    write: bool,
    cancel: Option<Arc<AtomicBool>>,
    on_progress: &(dyn Fn(ConvertProgress) + Sync),
) -> Result<ConvertReport, CommandError> {
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let ids = match track_ids {
        Some(ids) => ids,
        None => convertible_tracks(&library)?,
    };
    Ok(convert::convert_tracks(
        &library,
        &ids,
        &ConvertOptions {
            write,
            threads: 0,
            cancel,
        },
        ProtectedRoots::global(),
        on_progress,
    )?)
}

#[tauri::command]
pub async fn check_integrity(
    state: State<'_, AppState>,
    track_ids: Option<Vec<TrackId>>,
    on_progress: Channel<IntegrityProgress>,
) -> Result<IntegrityRunReport, CommandError> {
    let slot = state.start_job("an integrity check")?;
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let cancel = slot.cancel_flag();
        run_integrity(&library_path, track_ids, cancel, &|progress| {
            let _ = on_progress.send(progress);
        })
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn export_tracks(
    state: State<'_, AppState>,
    track_ids: Vec<TrackId>,
    folder: String,
    settings: ExportSettings,
    on_progress: Channel<ExportProgress>,
) -> Result<ExportReport, CommandError> {
    let slot = state.start_job("a track export")?;
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        let options = ExportOptions {
            threads: 0,
            cancel: Some(slot.cancel_flag()),
        };
        Ok(export::export_tracks(
            &library,
            &track_ids,
            &PathBuf::from(folder),
            &settings,
            &options,
            ProtectedRoots::global(),
            &|progress| {
                let _ = on_progress.send(progress);
            },
        )?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// The players a USB export can target, with what each reads.
#[tauri::command]
pub fn player_profiles() -> Vec<PlayerProfile> {
    players::player_profiles()
}

/// Checks the tracks against the players and the drive `folder` is on.
/// Writes nothing.
#[tauri::command(async)]
pub fn plan_player_export(
    state: State<'_, AppState>,
    track_ids: Vec<TrackId>,
    folder: String,
    players: Vec<Player>,
) -> Result<PlayerExportPlan, CommandError> {
    state.with_own_library(|library| {
        players::plan_player_export(library, &track_ids, Path::new(&folder), &players)
    })
}

/// Exports for the players: copies what they read, converts the rest.
#[tauri::command]
pub async fn export_for_players(
    state: State<'_, AppState>,
    track_ids: Vec<TrackId>,
    folder: String,
    players: Vec<Player>,
    on_progress: Channel<ExportProgress>,
) -> Result<ExportReport, CommandError> {
    let slot = state.start_job("a player export")?;
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        let options = ExportOptions {
            threads: 0,
            cancel: Some(slot.cancel_flag()),
        };
        Ok(export::export_for_players(
            &library,
            &track_ids,
            &PathBuf::from(folder),
            &players,
            &options,
            ProtectedRoots::global(),
            &|progress| {
                let _ = on_progress.send(progress);
            },
        )?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command(async)]
pub fn usb_profiles(state: State<'_, AppState>) -> Result<Vec<UsbProfile>, CommandError> {
    state.with_library(|library| usb::profiles(library))
}

#[tauri::command(async)]
pub fn save_usb_profile(
    state: State<'_, AppState>,
    profile: UsbProfile,
) -> Result<UsbProfile, CommandError> {
    state.with_library(|library| usb::save_profile(library, profile))
}

#[tauri::command(async)]
pub fn delete_usb_profile(state: State<'_, AppState>, name: String) -> Result<(), CommandError> {
    state.with_library(|library| usb::delete_profile(library, &name))
}

#[tauri::command]
pub async fn preview_usb_export(
    state: State<'_, AppState>,
    profile: UsbProfile,
    selection: UsbSelection,
) -> Result<UsbPlan, CommandError> {
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        Ok(usb::preview(
            &library,
            &profile,
            &selection,
            ProtectedRoots::global(),
        )?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn run_usb_export(
    state: State<'_, AppState>,
    profile: UsbProfile,
    selection: UsbSelection,
    token: String,
    on_progress: Channel<ExportProgress>,
) -> Result<UsbReport, CommandError> {
    let slot = state.start_job("a USB export")?;
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        Ok(usb::export(
            &library,
            &profile,
            &selection,
            Some(&token),
            ProtectedRoots::global(),
            &slot.cancel_flag(),
            &|progress| {
                let _ = on_progress.send(progress);
            },
        )?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Tracks whose latest integrity check found errors inside the music.
#[tauri::command(async)]
pub fn damaged_tracks(state: State<'_, AppState>) -> Result<Vec<TrackId>, CommandError> {
    state.with_library(|library| {
        library
            .tracks_with_integrity_errors()
            .map_err(CoreError::from)
    })
}

/// Previews converting the given tracks (or every WAV and AIFF track).
#[tauri::command]
pub async fn plan_conversion(
    state: State<'_, AppState>,
    track_ids: Option<Vec<TrackId>>,
) -> Result<ConvertReport, CommandError> {
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        run_convert(&library_path, track_ids, false, None, &|_| {})
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn convert_tracks(
    state: State<'_, AppState>,
    track_ids: Option<Vec<TrackId>>,
    on_progress: Channel<ConvertProgress>,
) -> Result<ConvertReport, CommandError> {
    let slot = state.start_job("a FLAC conversion")?;
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let cancel = slot.cancel_flag();
        run_convert(&library_path, track_ids, true, Some(cancel), &|progress| {
            let _ = on_progress.send(progress);
        })
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command(async)]
pub fn discard_conversion(
    state: State<'_, AppState>,
    track_id: TrackId,
) -> Result<bool, CommandError> {
    state.with_library(|library| {
        convert::discard_conversion(library, track_id, ProtectedRoots::global())
    })
}

/// Tracks whose latest import check found something DJ apps are likely to
/// refuse.
#[tauri::command(async)]
pub fn import_problem_tracks(state: State<'_, AppState>) -> Result<Vec<TrackId>, CommandError> {
    state.with_library(|library| {
        library
            .tracks_with_import_problems()
            .map_err(CoreError::from)
    })
}

/// Tracks in vibes whose import check found something, for a warning
/// before syncing.
#[tauri::command(async)]
pub fn sync_preflight(state: State<'_, AppState>) -> Result<Vec<ImportCheck>, CommandError> {
    state.with_library(|library| import_check::sync_preflight(library))
}

/// Whether the import check shows the opt-in Info-frame caution.
#[tauri::command(async)]
pub fn show_info_frame_caution(state: State<'_, AppState>) -> Result<bool, CommandError> {
    state.with_library(|library| import_check::shows_info_frame(library))
}

#[tauri::command(async)]
pub fn set_show_info_frame_caution(
    state: State<'_, AppState>,
    show: bool,
) -> Result<bool, CommandError> {
    state.with_library(|library| {
        import_check::set_shows_info_frame(library, show)?;
        import_check::shows_info_frame(library)
    })
}

/// Previews repaired copies of the given tracks (or every repairable one).
#[tauri::command(async)]
pub fn plan_repair(
    state: State<'_, AppState>,
    track_ids: Option<Vec<TrackId>>,
) -> Result<RepairReport, CommandError> {
    repair_preview(&state, track_ids.as_deref())
}

/// Reads the files, so it keeps off the shared library lock.
fn repair_preview(
    state: &AppState,
    track_ids: Option<&[TrackId]>,
) -> Result<RepairReport, CommandError> {
    state.with_own_library(|library| {
        import_check::repair_tracks(library, track_ids, false, ProtectedRoots::global())
    })
}

/// Writes verified repaired copies next to the originals. They wait for
/// relocation like converted FLACs.
#[tauri::command]
pub async fn repair_tracks(
    state: State<'_, AppState>,
    track_ids: Option<Vec<TrackId>>,
) -> Result<RepairReport, CommandError> {
    let _slot = state.start_job("a file repair")?;
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let mut library = Library::open(&library_path).map_err(CoreError::from)?;
        Ok(import_check::repair_tracks(
            &mut library,
            track_ids.as_deref(),
            true,
            ProtectedRoots::global(),
        )?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;
    use crate::commands::library::tests::scanned_state;

    #[test]
    fn a_repair_preview_does_not_wait_for_the_shared_library() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let (done, answer) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            state
                .with_library(|_| {
                    scope.spawn(|| done.send(repair_preview(&state, None).is_ok()));
                    let answer = answer.recv_timeout(Duration::from_secs(30));
                    assert_eq!(answer, Ok(true), "answers while the lock is held");
                    Ok(())
                })
                .expect("library");
        });
    }
}
