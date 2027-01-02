//! Syncing vibes to DJ software.

#[cfg(desktop)]
use std::path::{Path, PathBuf};

#[cfg(desktop)]
use overtone_core::dj_write::{self, InterruptedWrite};
#[cfg(desktop)]
use overtone_core::fs::ProtectedRoots;
use overtone_core::library::SyncRun;
#[cfg(desktop)]
use overtone_core::model::{Block, BlockId};
#[cfg(desktop)]
use overtone_core::rekordbox_db::{self, RekordboxTagPlan, RekordboxTagReport};
#[cfg(desktop)]
use overtone_core::restore::{self, BackupRef, RestorePlan, RestoreReport, SyncBackup};
#[cfg(desktop)]
use overtone_core::sync::{
    self, RekordboxExportPlan, RekordboxExportReport, SeratoKeptOrder, SeratoSyncPlan,
    SeratoSyncReport,
};
#[cfg(desktop)]
use overtone_core::traktor::{self as traktor_sync, TraktorSyncPlan, TraktorSyncReport};
use tauri::State;

use crate::error::CommandError;
use crate::ipc::RunningApps;
use crate::state::AppState;

#[cfg(desktop)]
pub fn running_apps() -> RunningApps {
    let running = sync::dj_apps_running();
    RunningApps {
        serato: running.serato,
        rekordbox: running.rekordbox,
        traktor: running.traktor,
    }
}

#[cfg(mobile)]
pub fn running_apps() -> RunningApps {
    RunningApps {
        serato: false,
        rekordbox: false,
        traktor: false,
    }
}

#[cfg(desktop)]
pub fn plan_serato(
    state: &AppState,
    serato_dir: Option<&Path>,
    keep: &[SeratoKeptOrder],
) -> Result<Vec<SeratoSyncPlan>, CommandError> {
    state.with_own_library(|library| sync::plan_serato_keeping(library, serato_dir, keep))
}

/// Puts a block's tracks in the order of its crate in `folder`, if that is
/// still `seen`, the order the preview showed.
#[cfg(desktop)]
fn take_order(
    state: &AppState,
    serato_dir: Option<&Path>,
    folder: &Path,
    block: BlockId,
    seen: &[PathBuf],
) -> Result<Block, CommandError> {
    state.with_own_library(|library| {
        let plans = sync::plan_serato(library, serato_dir)?;
        sync::take_serato_order(library, &plans, block, Some(folder), Some(seen))
    })
}

/// Settles any interrupted DJ writes first so plans and writes operate on
/// settled files, matching the CLI's pre-write recovery.
#[cfg(desktop)]
fn with_recovered_library<T>(
    state: &AppState,
    roots: &ProtectedRoots,
    f: impl FnOnce(&mut overtone_core::library::Library) -> Result<T, overtone_core::CoreError>,
) -> Result<T, CommandError> {
    state.with_own_library(|library| {
        dj_write::recover(library, roots)?;
        f(library)
    })
}

/// Re-plans so the write matches the library now, then applies. A sync that
/// stopped partway is settled first, since the plan reads the files it left.
#[cfg(desktop)]
pub fn apply_serato(
    state: &AppState,
    serato_dir: Option<&Path>,
    keep: &[SeratoKeptOrder],
    roots: &ProtectedRoots,
) -> Result<SeratoSyncReport, CommandError> {
    with_recovered_library(state, roots, |library| {
        let plans = sync::plan_serato_keeping(library, serato_dir, keep)?;
        sync::apply_serato(library, &plans, roots)
    })
}

#[cfg(desktop)]
pub fn plan_rekordbox(
    state: &AppState,
    path: Option<&Path>,
) -> Result<RekordboxExportPlan, CommandError> {
    state.with_own_library(|library| sync::plan_rekordbox_export(library, path))
}

#[cfg(desktop)]
pub fn export_rekordbox(
    state: &AppState,
    path: Option<&Path>,
    roots: &ProtectedRoots,
) -> Result<RekordboxExportReport, CommandError> {
    with_recovered_library(state, roots, |library| {
        sync::export_rekordbox_xml(library, path, roots)
    })
}

#[cfg(desktop)]
pub fn plan_rekordbox_my_tags(
    state: &AppState,
    db: Option<&Path>,
) -> Result<RekordboxTagPlan, CommandError> {
    state.with_own_library(|library| rekordbox_db::plan_rekordbox_tags(library, db))
}

#[cfg(desktop)]
pub fn apply_rekordbox_my_tags(
    state: &AppState,
    db: Option<&Path>,
    roots: &ProtectedRoots,
) -> Result<RekordboxTagReport, CommandError> {
    with_recovered_library(state, roots, |library| {
        rekordbox_db::apply_rekordbox_tags(library, db, roots)
    })
}

#[cfg(desktop)]
pub fn plan_traktor(
    state: &AppState,
    collection: Option<&Path>,
) -> Result<TraktorSyncPlan, CommandError> {
    state.with_own_library(|library| traktor_sync::plan_traktor_sync(library, collection))
}

#[cfg(desktop)]
pub fn apply_traktor(
    state: &AppState,
    collection: Option<&Path>,
    roots: &ProtectedRoots,
) -> Result<TraktorSyncReport, CommandError> {
    with_recovered_library(state, roots, |library| {
        traktor_sync::apply_traktor_sync(library, collection, roots)
    })
}

#[cfg(desktop)]
fn plan_backup_restore(state: &AppState, run_id: i64) -> Result<RestorePlan, CommandError> {
    state.with_own_library(|library| restore::plan_restore(library, &BackupRef::Run(run_id)))
}

pub fn history(state: &AppState, limit: u32) -> Result<Vec<SyncRun>, CommandError> {
    state.with_library(|library| Ok(library.sync_runs(limit)?))
}

#[tauri::command(async)]
pub fn dj_apps_running() -> RunningApps {
    running_apps()
}

#[cfg(desktop)]
#[tauri::command(async)]
pub fn plan_serato_sync(
    state: State<'_, AppState>,
    serato_dir: Option<String>,
    keep: Vec<SeratoKeptOrder>,
) -> Result<Vec<SeratoSyncPlan>, CommandError> {
    plan_serato(&state, serato_dir.as_deref().map(Path::new), &keep)
}

#[cfg(desktop)]
#[tauri::command(async)]
pub fn take_serato_order(
    state: State<'_, AppState>,
    serato_dir: Option<String>,
    folder: String,
    block_id: BlockId,
    seen: Vec<PathBuf>,
) -> Result<Block, CommandError> {
    take_order(
        &state,
        serato_dir.as_deref().map(Path::new),
        Path::new(&folder),
        block_id,
        &seen,
    )
}

#[cfg(desktop)]
#[tauri::command(async)]
pub fn apply_serato_sync(
    state: State<'_, AppState>,
    serato_dir: Option<String>,
    keep: Vec<SeratoKeptOrder>,
) -> Result<SeratoSyncReport, CommandError> {
    apply_serato(
        &state,
        serato_dir.as_deref().map(Path::new),
        &keep,
        ProtectedRoots::global(),
    )
}

/// `path` defaults to `rekordbox.xml` in the app data folder.
#[cfg(desktop)]
#[tauri::command(async)]
pub fn plan_rekordbox_export(
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<RekordboxExportPlan, CommandError> {
    plan_rekordbox(&state, path.as_deref().map(Path::new))
}

#[cfg(desktop)]
#[tauri::command(async)]
pub fn export_rekordbox_xml(
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<RekordboxExportReport, CommandError> {
    export_rekordbox(
        &state,
        path.as_deref().map(Path::new),
        ProtectedRoots::global(),
    )
}

/// `db` defaults to `~/Library/Pioneer/rekordbox/master.db`. Planning reads
/// a copy, so it works while Rekordbox is open.
#[cfg(desktop)]
#[tauri::command(async)]
pub fn plan_rekordbox_tags(
    state: State<'_, AppState>,
    db: Option<String>,
) -> Result<RekordboxTagPlan, CommandError> {
    plan_rekordbox_my_tags(&state, db.as_deref().map(Path::new))
}

#[cfg(desktop)]
#[tauri::command(async)]
pub fn apply_rekordbox_tags(
    state: State<'_, AppState>,
    db: Option<String>,
) -> Result<RekordboxTagReport, CommandError> {
    apply_rekordbox_my_tags(
        &state,
        db.as_deref().map(Path::new),
        ProtectedRoots::global(),
    )
}

/// `collection` defaults to the only `collection.nml` Traktor has.
#[cfg(desktop)]
#[tauri::command(async)]
pub fn plan_traktor_sync(
    state: State<'_, AppState>,
    collection: Option<String>,
) -> Result<TraktorSyncPlan, CommandError> {
    plan_traktor(&state, collection.as_deref().map(Path::new))
}

#[cfg(desktop)]
#[tauri::command(async)]
pub fn apply_traktor_sync(
    state: State<'_, AppState>,
    collection: Option<String>,
) -> Result<TraktorSyncReport, CommandError> {
    apply_traktor(
        &state,
        collection.as_deref().map(Path::new),
        ProtectedRoots::global(),
    )
}

/// The backups of the runs `sync_history` returns for the same `limit`.
#[cfg(desktop)]
#[tauri::command(async)]
pub fn sync_backups(
    state: State<'_, AppState>,
    limit: u32,
) -> Result<Vec<SyncBackup>, CommandError> {
    state.with_own_library(|library| restore::sync_backups(library, limit))
}

/// Finishes or undoes syncs and restores that stopped partway, and returns
/// every one it found.
#[cfg(desktop)]
#[tauri::command(async)]
pub fn recover_syncs(state: State<'_, AppState>) -> Result<Vec<InterruptedWrite>, CommandError> {
    state.with_own_library(|library| dj_write::recover(library, ProtectedRoots::global()))
}

/// Stops tracking an interrupted write, leaving the files as they are.
#[cfg(desktop)]
#[tauri::command(async)]
pub fn keep_interrupted_sync(state: State<'_, AppState>, id: String) -> Result<(), CommandError> {
    state.with_own_library(|library| dj_write::keep_current(library, ProtectedRoots::global(), &id))
}

#[cfg(desktop)]
#[tauri::command(async)]
pub fn plan_sync_restore(
    state: State<'_, AppState>,
    run_id: i64,
) -> Result<RestorePlan, CommandError> {
    plan_backup_restore(&state, run_id)
}

/// Restores what the preview with this `token` showed.
#[cfg(desktop)]
#[tauri::command(async)]
pub fn apply_sync_restore(
    state: State<'_, AppState>,
    run_id: i64,
    token: String,
) -> Result<RestoreReport, CommandError> {
    let roots = ProtectedRoots::global();
    with_recovered_library(&state, roots, |library| {
        restore::apply_restore(library, &BackupRef::Run(run_id), Some(&token), roots)
    })
}

#[cfg(mobile)]
fn sync_unavailable() -> CommandError {
    CommandError::unavailable("DJ software sync is only available on desktop.")
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn plan_serato_sync(
    _state: State<'_, AppState>,
    _serato_dir: Option<String>,
) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn take_serato_order(_state: State<'_, AppState>) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn apply_serato_sync(
    _state: State<'_, AppState>,
    _serato_dir: Option<String>,
) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn plan_rekordbox_export(
    _state: State<'_, AppState>,
    _path: Option<String>,
) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn export_rekordbox_xml(
    _state: State<'_, AppState>,
    _path: Option<String>,
) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn plan_rekordbox_tags(
    _state: State<'_, AppState>,
    _db: Option<String>,
) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn apply_rekordbox_tags(
    _state: State<'_, AppState>,
    _db: Option<String>,
) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn plan_traktor_sync(
    _state: State<'_, AppState>,
    _collection: Option<String>,
) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn apply_traktor_sync(
    _state: State<'_, AppState>,
    _collection: Option<String>,
) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn sync_backups(_state: State<'_, AppState>, _limit: u32) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn recover_syncs(_state: State<'_, AppState>) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn keep_interrupted_sync(_state: State<'_, AppState>, _id: String) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn plan_sync_restore(_state: State<'_, AppState>, _run_id: i64) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[cfg(mobile)]
#[tauri::command(async)]
pub fn apply_sync_restore(
    _state: State<'_, AppState>,
    _run_id: i64,
    _token: String,
) -> Result<(), CommandError> {
    Err(sync_unavailable())
}

#[tauri::command(async)]
pub fn sync_history(state: State<'_, AppState>, limit: u32) -> Result<Vec<SyncRun>, CommandError> {
    history(&state, limit)
}

#[cfg(all(test, desktop))]
mod tests {
    use overtone_core::model::ErrorCode;
    use overtone_sync_serato::CrateFile;
    use tempfile::TempDir;

    use super::*;
    use crate::commands::library::{tests::scanned_state, tracks};
    use crate::commands::vibes;

    #[test]
    fn plans_a_serato_sync_without_writing_and_history_starts_empty() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = tracks(&state).expect("tracks")[0].id;
        let vibe = vibes::create(&state, "Dubs").expect("vibe");
        vibes::assign(&state, &[id], vibe.id).expect("assign");

        let serato_dir = dir.path().join("_Serato_");
        let plans = plan_serato(&state, Some(&serato_dir), &[]).expect("plan");
        assert_eq!(plans.len(), 1);
        assert!(!serato_dir.exists(), "planning writes nothing");
        assert!(history(&state, 10).expect("history").is_empty());
    }

    #[test]
    fn takes_an_order_changed_in_serato_into_the_block() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 2);
        let ids: Vec<_> = tracks(&state)
            .expect("tracks")
            .iter()
            .map(|t| t.id)
            .collect();
        let block = state
            .with_own_library(|library| Ok(library.create_block("Peak", &ids)?))
            .expect("block");
        let serato_dir = dir.path().join("_Serato_");
        let folders = dj_write::SyncFolders::under(dir.path());
        let apply = || {
            state
                .with_own_library(|library| {
                    let plans = sync::plan_serato(library, Some(&serato_dir))?;
                    sync::apply_serato_with(
                        library,
                        &plans,
                        &folders,
                        &ProtectedRoots::none(),
                        &|_| Ok(()),
                    )
                })
                .expect("apply");
        };
        apply();

        // Serato saves the crate with the two tracks the other way round.
        let file = serato_dir.join("Subcrates/Overtone%%Blocks%%Peak.crate");
        let mut saved = CrateFile::parse(&std::fs::read(&file).expect("read")).expect("parse");
        let mut order = saved.track_paths().expect("paths");
        order.reverse();
        saved.set_track_paths(&order);
        std::fs::write(&file, saved.to_bytes().expect("bytes")).expect("write");

        let plans = plan_serato(&state, Some(&serato_dir), &[]).expect("plan");
        let reorder = &plans[0].reorders[0];
        assert!(!plans[0].has_changes());
        let take = |seen: &[PathBuf]| {
            take_order(
                &state,
                Some(&serato_dir),
                &plans[0].serato_dir,
                block.id,
                seen,
            )
        };
        assert!(take(&[]).is_err(), "not the order the preview showed");
        let taken = take(&reorder.tracks).expect("take");
        let after: Vec<_> = taken.tracks.iter().map(|t| t.track_id).collect();
        assert_eq!(after, [ids[1], ids[0]]);
        let again = plan_serato(&state, Some(&serato_dir), &[]).expect("again");
        assert!(again[0].reorders.is_empty() && !again[0].has_changes());
    }

    #[test]
    fn plans_and_exports_rekordbox_xml_to_an_explicit_path() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = tracks(&state).expect("tracks")[0].id;
        let vibe = vibes::create(&state, "Dubs").expect("vibe");
        vibes::assign(&state, &[id], vibe.id).expect("assign");

        let xml = dir.path().join("rekordbox.xml");
        let plan = plan_rekordbox(&state, Some(&xml)).expect("plan");
        assert_eq!((plan.track_count, plan.playlist_count), (1, 1));
        assert!(plan.changed && !plan.exists);
        assert!(!xml.exists(), "planning writes nothing");

        // With its own folders, so the test never touches Overtone's real ones.
        let folders = dj_write::SyncFolders::under(dir.path());
        let report = state
            .with_own_library(|library| {
                sync::export_rekordbox_xml_with(
                    library,
                    Some(&xml),
                    &folders,
                    &ProtectedRoots::none(),
                )
            })
            .expect("export");
        assert!(report.changed && report.backup_path.is_none());
        assert!(xml.exists());
        assert!(!plan_rekordbox(&state, Some(&xml)).expect("again").changed);
        assert_eq!(history(&state, 10).expect("history").len(), 1);
        let err = plan_backup_restore(&state, 1).expect_err("it replaced nothing");
        assert_eq!(err.code, ErrorCode::Restore);
    }
}
