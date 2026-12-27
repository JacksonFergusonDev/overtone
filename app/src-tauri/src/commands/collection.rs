//! Preview a selected collection and apply the exact approved plan.

use std::sync::{Arc, Mutex, PoisonError};

use overtone_companion::CompanionOp;
use overtone_core::CoreError;
use overtone_core::collection_import::{
    CollectionBatchPlan, CollectionBatchPreview, CollectionImportResult, CollectionScan,
    CollectionSource, CollectionStats, apply_collection_batch,
};
use overtone_core::library::Library;
use overtone_core::model::VibePath;
use serde::Serialize;
use tauri::State;
use ts_rs::TS;

use super::{companion, join_error};
use crate::error::CommandError;
use crate::state::AppState;

#[derive(Default)]
pub struct CollectionSession {
    pending: Mutex<Pending>,
    /// What the sources held when they were last read, so an edit to a rule
    /// doesn't read them again.
    scan: Arc<Mutex<CollectionScan>>,
}

#[derive(Default)]
struct Pending {
    revision: u32,
    plan: Option<Arc<CollectionBatchPlan>>,
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct CollectionReview {
    pub revision: u32,
    pub preview: CollectionBatchPreview,
}

fn poisoned<T>(_: PoisonError<T>) -> CommandError {
    CommandError::internal("collection preview lock poisoned")
}

#[tauri::command]
pub async fn preview_collection(
    state: State<'_, AppState>,
    session: State<'_, CollectionSession>,
    sources: Vec<CollectionSource>,
    combine_folders: Vec<VibePath>,
    rescan: bool,
) -> Result<CollectionReview, CommandError> {
    let revision = {
        let mut pending = session.pending.lock().map_err(poisoned)?;
        pending.revision = pending.revision.wrapping_add(1);
        pending.plan = None;
        pending.revision
    };
    let library_path = state.library_path().to_path_buf();
    let scan = Arc::clone(&session.scan);
    let plan = tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        // A scan only ever holds sources that were read in full.
        let mut scan = scan.lock().unwrap_or_else(PoisonError::into_inner);
        let plan = scan.plan(&library, sources, combine_folders, rescan)?;
        if library_path.canonicalize().is_ok_and(|path| {
            plan.preview
                .folders
                .iter()
                .any(|folder| path.starts_with(&folder.root))
        }) {
            return Err(CoreError::Collection(
                "Choose a source outside Overtone’s library database folder.".to_owned(),
            ));
        }
        Ok(plan)
    })
    .await
    .map_err(|err| join_error(&err))??;
    let mut pending = session.pending.lock().map_err(poisoned)?;
    if revision != pending.revision {
        return Err(CoreError::CollectionChanged.into());
    }
    let preview = plan.preview.clone();
    pending.plan = Some(Arc::new(plan));
    Ok(CollectionReview { revision, preview })
}

#[tauri::command]
pub async fn collection_stats(
    session: State<'_, CollectionSession>,
    revision: u32,
) -> Result<CollectionStats, CommandError> {
    let plan = {
        let pending = session.pending.lock().map_err(poisoned)?;
        if revision != pending.revision {
            return Err(CoreError::CollectionChanged.into());
        }
        pending.plan.clone().ok_or(CoreError::CollectionChanged)?
    };
    tauri::async_runtime::spawn_blocking(move || plan.stats())
        .await
        .map_err(|err| join_error(&err))
}

#[tauri::command]
pub async fn import_collection(
    state: State<'_, AppState>,
    session: State<'_, CollectionSession>,
    revision: u32,
) -> Result<CollectionImportResult, CommandError> {
    let approved = {
        let mut pending = session.pending.lock().map_err(poisoned)?;
        if revision != pending.revision {
            return Err(CoreError::CollectionChanged.into());
        }
        pending.plan.take().ok_or(CoreError::CollectionChanged)?
    };
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        let backup = library
            .backup_directory()
            .ok_or_else(|| CommandError::internal("library database has no backup folder"))?;
        apply_collection_batch(
            &library,
            &approved,
            &backup,
            |library, created, assigned| {
                for vibe in created {
                    companion::record_global_op(
                        library,
                        &CompanionOp::VibeCreate {
                            path: vibe.path.to_string(),
                        },
                    )?;
                }
                for &(track_id, vibe_id) in assigned {
                    let path = library.vibe(vibe_id)?.path;
                    companion::record_vibe_unknown_to_hosts(library, &[track_id], vibe_id, &path)?;
                    companion::record_track_vibe_op(
                        library,
                        track_id,
                        Some(vibe_id),
                        |remote_track_id| CompanionOp::VibeAssign {
                            remote_track_id,
                            vibe_slug: path.slug(),
                            vibe_id: None,
                        },
                    )?;
                }
                Ok(())
            },
        )
        .map_err(CommandError::from)
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn discover_collection()
-> Result<Vec<overtone_core::collection_import::CollectionCandidate>, CommandError> {
    tauri::async_runtime::spawn_blocking(|| {
        std::env::home_dir().map_or_else(Vec::new, |home| {
            overtone_core::collection_import::discover_collection(
                &home.join("Music"),
                std::path::Path::new("/Volumes"),
            )
        })
    })
    .await
    .map_err(|err| join_error(&err))
}
