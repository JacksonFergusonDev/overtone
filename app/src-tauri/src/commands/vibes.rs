//! Vibe tree editing and track assignment.

use overtone_core::library::{Library, LibraryError};
use overtone_core::model::{TrackId, Vibe, VibeId};
use tauri::State;

use super::parse_vibe;
use crate::error::CommandError;
use crate::state::AppState;

pub fn vibes(state: &AppState) -> Result<Vec<Vibe>, CommandError> {
    state.with_library(|library| Ok(library.vibes()?))
}

pub fn create(state: &AppState, path: &str) -> Result<Vibe, CommandError> {
    let path = parse_vibe(path)?;
    state.with_library(|library| {
        library.transaction(|library| {
            let vibe = library.create_vibe(&path)?;
            overtone_companion::outbox::record_global_op(
                library,
                &overtone_companion::CompanionOp::VibeCreate {
                    path: vibe.path.to_string(),
                },
            )?;
            Ok(vibe)
        })
    })
}

pub fn rename(state: &AppState, id: VibeId, new_path: &str) -> Result<Vibe, CommandError> {
    let new_path = parse_vibe(new_path)?;
    edit_path(state, id, |library| library.rename_vibe(id, &new_path))
}

fn edit_path(
    state: &AppState,
    id: VibeId,
    edit: impl FnOnce(&Library) -> Result<Vibe, LibraryError>,
) -> Result<Vibe, CommandError> {
    state.with_library(|library| {
        library.transaction(|library| {
            let old = library.vibe(id)?;
            let vibe = edit(library)?;
            if old.path == vibe.path {
                return Ok(vibe);
            }
            let remote_ids = overtone_companion::outbox::remote_vibe_ids(library, id)?;
            let old_slug = old.path.slug();
            overtone_companion::outbox::record_global_vibe_op(
                library,
                &overtone_companion::CompanionOp::VibeRename {
                    old_slug,
                    new_path: vibe.path.to_string(),
                    vibe_id: None,
                },
                &remote_ids,
            )?;
            Ok(vibe)
        })
    })
}

pub fn delete(state: &AppState, id: VibeId) -> Result<(), CommandError> {
    state.with_library(|library| {
        library.transaction(|library| {
            let slug = library.vibe(id)?.path.slug();
            // Read first: the mapping goes with the Vibe.
            let remote_ids = overtone_companion::outbox::remote_vibe_ids(library, id)?;
            library.delete_vibe(id)?;
            overtone_companion::outbox::record_global_vibe_op(
                library,
                &overtone_companion::CompanionOp::VibeDelete {
                    slug,
                    vibe_id: None,
                },
                &remote_ids,
            )?;
            Ok(())
        })
    })
}

pub fn assign(state: &AppState, tracks: &[TrackId], id: VibeId) -> Result<(), CommandError> {
    state.with_library(|library| {
        library.transaction(|library| {
            library.assign_vibe(tracks, id)?;
            let path = library.vibe(id)?.path;
            overtone_companion::outbox::record_vibe_unknown_to_hosts(library, tracks, id, &path)?;
            let slug = path.slug();
            for &track_id in tracks {
                let vibe_slug = slug.clone();
                overtone_companion::outbox::record_track_vibe_op(
                    library,
                    track_id,
                    Some(id),
                    |remote_track_id| overtone_companion::CompanionOp::VibeAssign {
                        remote_track_id,
                        vibe_slug,
                        vibe_id: None,
                    },
                )?;
            }
            Ok(())
        })
    })
}

pub fn unassign(state: &AppState, tracks: &[TrackId], id: VibeId) -> Result<(), CommandError> {
    state.with_library(|library| {
        library.transaction(|library| {
            library.unassign_vibe(tracks, id)?;
            let slug = library.vibe(id)?.path.slug();
            for &track_id in tracks {
                let vibe_slug = slug.clone();
                overtone_companion::outbox::record_track_vibe_op(
                    library,
                    track_id,
                    Some(id),
                    |remote_track_id| overtone_companion::CompanionOp::VibeUnassign {
                        remote_track_id,
                        vibe_slug,
                        vibe_id: None,
                    },
                )?;
            }
            Ok(())
        })
    })
}

#[tauri::command(async)]
pub fn list_vibes(state: State<'_, AppState>) -> Result<Vec<Vibe>, CommandError> {
    vibes(&state)
}

#[tauri::command(async)]
pub fn create_vibe(state: State<'_, AppState>, path: String) -> Result<Vibe, CommandError> {
    create(&state, &path)
}

#[tauri::command(async)]
pub fn rename_vibe(
    state: State<'_, AppState>,
    vibe_id: VibeId,
    new_path: String,
) -> Result<Vibe, CommandError> {
    rename(&state, vibe_id, &new_path)
}

#[tauri::command(async)]
pub fn move_vibe(
    state: State<'_, AppState>,
    vibe_id: VibeId,
    parent_id: Option<VibeId>,
) -> Result<Vibe, CommandError> {
    edit_path(&state, vibe_id, |library| {
        library.move_vibe(vibe_id, parent_id)
    })
}

#[tauri::command(async)]
pub fn delete_vibe(state: State<'_, AppState>, vibe_id: VibeId) -> Result<(), CommandError> {
    delete(&state, vibe_id)
}

#[tauri::command(async)]
pub fn assign_vibe(
    state: State<'_, AppState>,
    track_ids: Vec<TrackId>,
    vibe_id: VibeId,
) -> Result<(), CommandError> {
    assign(&state, &track_ids, vibe_id)
}

#[tauri::command(async)]
pub fn unassign_vibe(
    state: State<'_, AppState>,
    track_ids: Vec<TrackId>,
    vibe_id: VibeId,
) -> Result<(), CommandError> {
    unassign(&state, &track_ids, vibe_id)
}

#[cfg(test)]
mod tests {
    use overtone_core::model::ErrorCode;
    use tempfile::TempDir;

    use super::*;
    use crate::commands::library::{tests::scanned_state, tracks};

    #[test]
    fn vibe_crud_and_assignment() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 2);
        let ids: Vec<TrackId> = tracks(&state)
            .expect("tracks")
            .iter()
            .map(|t| t.id)
            .collect();

        let deep = create(&state, "Dubs/Deep").expect("create");
        assert_eq!(deep.path.to_string(), "Dubs/Deep");
        assert_eq!(
            create(&state, "Dubs/Deep").expect("again").id,
            deep.id,
            "creating an existing vibe returns it"
        );
        assert_eq!(
            create(&state, "bad%%name").expect_err("bad").code,
            ErrorCode::InvalidVibe
        );

        assign(&state, &ids, deep.id).expect("assign");
        let all = vibes(&state).expect("vibes");
        assert_eq!(
            all.iter()
                .find(|v| v.id == deep.id)
                .expect("deep")
                .track_count,
            2
        );
        assert!(
            tracks(&state)
                .expect("tracks")
                .iter()
                .all(|t| t.vibes == vec![deep.id])
        );

        unassign(&state, &ids[..1], deep.id).expect("unassign");
        let t = tracks(&state).expect("tracks");
        assert_eq!(t.iter().filter(|t| t.vibes.contains(&deep.id)).count(), 1);

        let renamed = rename(&state, deep.id, "Rollers/Deep").expect("rename");
        assert_eq!(renamed.path.to_string(), "Rollers/Deep");
        assert_eq!(
            rename(&state, VibeId(999), "X").expect_err("unknown").code,
            ErrorCode::NotFound
        );

        delete(&state, renamed.id).expect("delete");
        assert!(
            vibes(&state)
                .expect("vibes")
                .iter()
                .all(|v| v.id != renamed.id)
        );
        assert_eq!(
            tracks(&state).expect("tracks").len(),
            2,
            "tracks are untouched"
        );
    }
}
