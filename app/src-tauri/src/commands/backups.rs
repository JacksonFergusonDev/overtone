//! Library backup and history commands. Full database work stays off the webview thread.

use std::path::{Path, PathBuf};

use overtone_core::library::{
    BackupInfo, BackupPolicy, BackupStatus, BackupVerification, Library, OrganizationEvent,
    OrganizationKind, RecoveryChange, RecoveryResult,
};
use overtone_core::{CoreError, backups};
use tauri::{AppHandle, Runtime, State};

use super::join_error;
use crate::error::CommandError;
use crate::state::AppState;

async fn with_library<T: Send + 'static>(
    path: PathBuf,
    operation: impl FnOnce(&Library) -> Result<T, CoreError> + Send + 'static,
) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        overtone_core::fs::ProtectedRoots::global()
            .check(&path)
            .map_err(CoreError::from)?;
        let library = Library::open_for_backup_work(&path).map_err(CoreError::from)?;
        operation(&library).map_err(CommandError::from)
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn library_backup_status(
    state: State<'_, AppState>,
) -> Result<BackupStatus, CommandError> {
    with_library(state.library_path().to_path_buf(), |library| {
        Ok(library.backup_status()?)
    })
    .await
}

#[tauri::command]
pub async fn create_library_backup(state: State<'_, AppState>) -> Result<BackupInfo, CommandError> {
    with_library(state.library_path().to_path_buf(), |library| {
        Ok(library.create_backup()?)
    })
    .await
}

#[tauri::command]
pub async fn set_library_backup_policy(
    state: State<'_, AppState>,
    policy: BackupPolicy,
) -> Result<BackupStatus, CommandError> {
    with_library(state.library_path().to_path_buf(), move |library| {
        Ok(library.update_backup_policy(policy)?)
    })
    .await
}

#[tauri::command]
pub async fn verify_library_backup(
    state: State<'_, AppState>,
    id: String,
) -> Result<BackupVerification, CommandError> {
    with_library(state.library_path().to_path_buf(), move |library| {
        Ok(library.verify_backup(&id)?)
    })
    .await
}

#[tauri::command]
pub async fn preview_library_recovery(
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<RecoveryChange>, CommandError> {
    with_library(state.library_path().to_path_buf(), move |library| {
        Ok(library.preview_recovery(&id)?)
    })
    .await
}

#[tauri::command]
pub async fn recover_library_organization(
    state: State<'_, AppState>,
    id: String,
    selected: Vec<String>,
) -> Result<RecoveryResult, CommandError> {
    with_library(state.library_path().to_path_buf(), move |library| {
        Ok(library.recover_organization(&id, &selected)?)
    })
    .await
}

#[tauri::command]
pub async fn library_organization_history(
    state: State<'_, AppState>,
    before: Option<i64>,
    kind: Option<OrganizationKind>,
) -> Result<Vec<OrganizationEvent>, CommandError> {
    with_library(state.library_path().to_path_buf(), move |library| {
        Ok(library.organization_history(before, 50, kind)?)
    })
    .await
}

#[tauri::command]
pub async fn export_library_archive(
    state: State<'_, AppState>,
    archive: String,
    snapshot: Option<String>,
) -> Result<BackupVerification, CommandError> {
    with_library(state.library_path().to_path_buf(), move |library| {
        backups::export(
            library,
            Path::new(&archive),
            snapshot.as_deref(),
            overtone_core::fs::ProtectedRoots::global(),
        )
    })
    .await
}

#[tauri::command]
pub async fn import_library_archive<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    archive: String,
) -> Result<BackupVerification, CommandError> {
    let path = state.library_path().to_path_buf();
    let verification = with_library(path.clone(), move |library| {
        backups::import(
            library,
            &path,
            Path::new(&archive),
            overtone_core::fs::ProtectedRoots::global(),
        )
    })
    .await?;
    super::library::allow_startup_directories(&app, &state);
    Ok(verification)
}

/// Also check while the desktop remains open across days. The shared open
/// path deduplicates automatic snapshots across processes.
#[cfg(desktop)]
pub fn start_periodic_backups(path: PathBuf) {
    let thread = std::thread::Builder::new()
        .name("library-backups".to_owned())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_hours(1));
                if path.is_file()
                    && let Err(error) = Library::open(&path)
                {
                    log::warn!("Couldn't open the library for its periodic backup: {error}");
                }
            }
        });
    if let Err(error) = thread {
        log::warn!("Couldn't start periodic library backups: {error}");
    }
}
