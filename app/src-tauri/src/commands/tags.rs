//! Mirroring vibes into file Comment tags, and restoring original Comments.

use overtone_core::CoreError;
use overtone_core::fs::ProtectedRoots;
use overtone_core::library::{COMMENT_FIELD, Library, LibraryError};
use overtone_core::model::TrackId;
use overtone_core::tags::{self, CommentChange, MirrorReport};
use tauri::{AppHandle, Manager, Runtime, State};

use super::{join_error, parse_vibe_core};
use crate::error::CommandError;
use crate::state::AppState;

/// Present tracks, optionally only those in `vibe`.
fn mirror_selection(library: &Library, vibe: Option<&str>) -> Result<Vec<TrackId>, CoreError> {
    let mut ids: Vec<TrackId> = library
        .tracks()?
        .into_iter()
        .filter(|track| track.missing_since.is_none())
        .map(|track| track.id)
        .collect();
    if let Some(name) = vibe {
        let path = parse_vibe_core(name)?;
        let found = library.vibe_by_path(&path)?.ok_or_else(|| {
            CoreError::Library(LibraryError::NotFoundByName {
                kind: "vibe",
                name: path.to_string(),
            })
        })?;
        let members = library.tracks_in_vibe(found.id)?;
        ids.retain(|id| members.contains(id));
    }
    Ok(ids)
}

pub fn plan(state: &AppState, vibe: Option<&str>) -> Result<Vec<CommentChange>, CommandError> {
    state.with_own_library(|library| {
        let ids = mirror_selection(library, vibe)?;
        tags::plan_vibe_mirroring(library, &ids)
    })
}

/// Re-plans so the write matches the files now, then writes. Claims the
/// background job slot, because two jobs rewriting one file at once would lose
/// the first one's change.
pub fn apply(
    state: &AppState,
    vibe: Option<&str>,
    roots: &ProtectedRoots,
) -> Result<MirrorReport, CommandError> {
    let _slot = state.start_job("a comment mirror")?;
    state.with_own_library(|library| {
        let ids = mirror_selection(library, vibe)?;
        let changes = tags::plan_vibe_mirroring(library, &ids)?;
        Ok(tags::apply_vibe_mirroring(library, &changes, roots))
    })
}

/// Puts the original Comments back, in the background job slot like [`apply`].
pub fn restore(state: &AppState, roots: &ProtectedRoots) -> Result<MirrorReport, CommandError> {
    let _slot = state.start_job("a comment restore")?;
    state.with_own_library(|library| {
        let ids = library.tracks_with_tag_snapshot(COMMENT_FIELD)?;
        Ok(tags::restore_original_comments(library, &ids, roots))
    })
}

#[tauri::command(async)]
pub fn plan_tag_mirror(
    state: State<'_, AppState>,
    vibe: Option<String>,
) -> Result<Vec<CommentChange>, CommandError> {
    plan(&state, vibe.as_deref())
}

#[tauri::command]
pub async fn apply_tag_mirror<R: Runtime>(
    app: AppHandle<R>,
    vibe: Option<String>,
) -> Result<MirrorReport, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        apply(
            &app.state::<AppState>(),
            vibe.as_deref(),
            ProtectedRoots::global(),
        )
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn restore_comments<R: Runtime>(app: AppHandle<R>) -> Result<MirrorReport, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        restore(&app.state::<AppState>(), ProtectedRoots::global())
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::commands::library::{tests::scanned_state, tracks};
    use crate::commands::vibes;

    #[test]
    fn mirror_plan_apply_and_restore_on_fixture_files() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 2);
        let ids: Vec<TrackId> = tracks(&state)
            .expect("tracks")
            .iter()
            .map(|t| t.id)
            .collect();
        let deep = vibes::create(&state, "Dubs/Deep").expect("vibe");
        vibes::assign(&state, &ids[..1], deep.id).expect("assign");

        let none = ProtectedRoots::none();
        let planned = plan(&state, None).expect("plan");
        assert_eq!(planned.len(), 1, "only the tagged track changes");
        assert_eq!(planned[0].track_id, ids[0]);
        assert!(
            planned[0]
                .after
                .as_deref()
                .expect("after")
                .contains("#dubs/deep")
        );
        assert_eq!(plan(&state, Some("Dubs/Deep")).expect("scoped").len(), 1);
        assert_eq!(
            plan(&state, Some("Nope")).expect_err("no vibe").code,
            "not_found"
        );
        assert_eq!(
            plan(&state, Some("a%%b")).expect_err("bad").code,
            "invalid_vibe"
        );

        // Another job may be rewriting the same files.
        let file = tracks(&state).expect("tracks")[0].path.clone();
        let before = std::fs::read(&file).expect("read");
        let job = state.start_job("an audit").expect("slot");
        assert_eq!(apply(&state, None, &none).expect_err("busy").code, "busy");
        assert_eq!(restore(&state, &none).expect_err("busy").code, "busy");
        assert_eq!(std::fs::read(&file).expect("read"), before);
        drop(job);

        let report = apply(&state, None, &none).expect("apply");
        assert_eq!(report.written, vec![ids[0]]);
        assert!(report.failed.is_empty());
        assert!(plan(&state, None).expect("replan").is_empty());

        let restored = restore(&state, &none).expect("restore");
        assert_eq!(restored.written, vec![ids[0]]);
        assert_eq!(plan(&state, None).expect("replan").len(), 1);
    }

    /// How long a short command (reading one track, as selecting a row
    /// does) waits while a tag mirror writes `TRACKS` files. Run with
    /// `cargo test --release -p overtone-app lock_wait -- --ignored --nocapture`.
    #[test]
    #[ignore = "benchmark"]
    fn lock_wait_during_tag_mirror() {
        const TRACKS: usize = 300;
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, TRACKS);
        let ids: Vec<TrackId> = tracks(&state)
            .expect("tracks")
            .iter()
            .map(|t| t.id)
            .collect();
        let vibe = vibes::create(&state, "Bench").expect("vibe");
        vibes::assign(&state, &ids, vibe.id).expect("assign");

        let done = std::sync::atomic::AtomicBool::new(false);
        let (job_ms, waits) = std::thread::scope(|scope| {
            let job = scope.spawn(|| {
                let started = std::time::Instant::now();
                let report = apply(&state, None, &ProtectedRoots::none()).expect("apply");
                assert_eq!(report.written.len(), TRACKS);
                done.store(true, std::sync::atomic::Ordering::Release);
                started.elapsed().as_secs_f64() * 1000.0
            });
            // Let the job take the lock first, as it would in the app.
            std::thread::sleep(std::time::Duration::from_millis(20));
            let mut waits = Vec::new();
            while !done.load(std::sync::atomic::Ordering::Acquire) {
                let started = std::time::Instant::now();
                state
                    .with_library(|library| Ok(library.track(ids[0])?))
                    .expect("track");
                waits.push(started.elapsed().as_secs_f64() * 1000.0);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            (job.join().expect("job"), waits)
        });
        let max = waits.iter().copied().fold(0.0, f64::max);
        println!(
            "tag mirror of {TRACKS} files: {job_ms:.0} ms | {} reads, longest wait {max:.1} ms",
            waits.len()
        );
    }
}
