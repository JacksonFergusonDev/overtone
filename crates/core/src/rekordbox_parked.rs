//! Repairs what older versions of Overtone could leave beside a `master.db`.
//!
//! They moved `master.db-wal` to `master.db-wal.overtone-stale` before
//! replacing the database and deleted it afterwards. A crash in between left
//! either the old database without the changes in its WAL, or the new one
//! with a leftover file. The backup made just before tells the two apart.

use std::path::{Path, PathBuf};

use overtone_fs::{Digest, ProtectedRoots};
use overtone_model::{DjApp, ErrorCode};
use overtone_sync_rekordbox::master_db::{self, MasterDb};

use crate::CoreError;
use crate::dj_write::{ClosedCheck, InterruptedState, InterruptedWrite, SyncFolders, WriteKind};
use crate::rekordbox_db::{sidecar, working_copy};
use crate::sync::file_name;

const PARKED: &str = "-wal.overtone-stale";

/// What to do with a parked WAL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repair {
    /// `master.db` is still the old one, so its WAL goes back.
    PutBack,
    /// `master.db` is the new one, which has these changes.
    Delete,
    /// It can't be told which, or Rekordbox has written since.
    Unknown,
}

/// Names the parked file beside `path` for "keep the current files".
pub(crate) fn id(path: &Path) -> String {
    format!(
        "parked-{}",
        &Digest::of_bytes(path.as_os_str().as_encoded_bytes()).blake3[..16]
    )
}

fn backups_dir(folders: &SyncFolders) -> PathBuf {
    folders.backups.join(WriteKind::RekordboxDb.backup_folder())
}

/// Backup folders whose WAL is the parked one.
fn backups_of(parked: &Digest, path: &Path, folders: &SyncFolders) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(backups_dir(folders)) else {
        return Vec::new();
    };
    let wal = file_name(&sidecar(path, "-wal"));
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|folder| {
            Digest::of_file(&folder.join(&wal)).is_ok_and(|d| d.as_ref() == Some(parked))
        })
        .collect()
}

/// Looks for a parked WAL beside `path`, without changing anything.
pub(crate) fn inspect(
    path: &Path,
    folders: &SyncFolders,
) -> Result<Option<(InterruptedWrite, Repair)>, CoreError> {
    let parked = sidecar(path, PARKED);
    let Some(digest) = Digest::of_file(&parked)? else {
        return Ok(None);
    };
    let backups = backups_of(&digest, path, folders);
    let mut repair = Repair::Unknown;
    let mut source = backups.first();
    // A WAL that is there now was written after Overtone stopped.
    if !sidecar(path, "-wal").exists() {
        for backup in &backups {
            let found = compare(path, backup)?;
            if found != Repair::Unknown {
                (repair, source) = (found, Some(backup));
                break;
            }
        }
    }
    let message = format!(
        "An earlier version of Overtone stopped partway through a sync to {}, and Rekordbox's newest changes are still in {} beside it.",
        path.display(),
        file_name(&parked)
    );
    Ok(Some((
        InterruptedWrite {
            id: id(path),
            app: Some(DjApp::Rekordbox),
            target: path.display().to_string(),
            started_at: None,
            restoring: false,
            state: InterruptedState::Pending,
            message,
            backup_path: source.map(|folder| folder.display().to_string()),
            run_id: None,
            damaged: false,
        },
        repair,
    )))
}

/// Tells whether `path` is the database in `backup` or the one a sync made
/// from it.
fn compare(path: &Path, backup: &Path) -> Result<Repair, CoreError> {
    let copy = backup.join(file_name(path));
    let live = Digest::of_file(path)?;
    if live.is_some() && live == Digest::of_file(&copy)? {
        return Ok(Repair::PutBack);
    }
    let same = || -> Result<bool, CoreError> {
        let (_now_dir, now) = working_copy(path)?;
        let (_then_dir, then) = working_copy(&copy)?;
        let (now, then) = (MasterDb::open(&now)?, MasterDb::open(&then)?);
        Ok(master_db::compare(&now, &then)?.is_empty())
    };
    // One that can't be read is for the user to decide about.
    Ok(if same().unwrap_or(false) {
        Repair::Delete
    } else {
        Repair::Unknown
    })
}

/// Repairs what a parked WAL beside `path` shows, when it is certain what
/// happened and Rekordbox is closed.
pub(crate) fn recover(
    path: &Path,
    folders: &SyncFolders,
    roots: &ProtectedRoots,
    closed: ClosedCheck<'_>,
) -> Result<Option<InterruptedWrite>, CoreError> {
    let parked = sidecar(path, PARKED);
    if !parked.exists() {
        return Ok(None);
    }
    if let Err(err) = closed(DjApp::Rekordbox) {
        if err.code() != ErrorCode::DjAppRunning {
            return Err(err);
        }
        return Ok(inspect(path, folders)?.map(|(mut found, _)| {
            found.state = InterruptedState::WaitingForApp;
            found.message = format!(
                "{} Quit Rekordbox, and Overtone will repair it. ({err}.)",
                found.message
            );
            found
        }));
    }
    let Some((mut found, repair)) = inspect(path, folders)? else {
        return Ok(None);
    };
    // Comparing took a while, so look again right before touching anything.
    if let Err(err) = closed(DjApp::Rekordbox) {
        if err.code() != ErrorCode::DjAppRunning {
            return Err(err);
        }
        found.state = InterruptedState::WaitingForApp;
        found.message = format!(
            "{} Quit Rekordbox, and Overtone will repair it. ({err}.)",
            found.message
        );
        return Ok(Some(found));
    }
    let done = match repair {
        Repair::PutBack => {
            overtone_fs::rename_guarded(roots, &parked, &sidecar(path, "-wal")).map(|()| {
                found.state = InterruptedState::Undone;
                "Overtone put them back, so the database is as it was before that sync."
            })
        }
        Repair::Delete => overtone_fs::remove_guarded(roots, &parked).map(|()| {
            found.state = InterruptedState::Finished;
            "The database already has them, so Overtone deleted that file."
        }),
        Repair::Unknown => {
            found.state = InterruptedState::NeedsDecision;
            Ok(
                "The database has changed since, so Overtone can't tell whether it has them, and left everything as it is.",
            )
        }
    };
    match done {
        // As after a sync's last replacement: it may have opened meanwhile.
        Ok(_) if repair == Repair::PutBack && closed(DjApp::Rekordbox).is_err() => {
            found.state = InterruptedState::Failed;
            found.message = format!(
                "{} Rekordbox opened while Overtone was putting them back. Quit Rekordbox now, without making changes, then check your library. The files from before that sync are in {}.",
                found.message,
                found.backup_path.as_deref().unwrap_or("Overtone's backups")
            );
        }
        Ok(what) => found.message = format!("{} {what}", found.message),
        Err(err) => {
            found.state = InterruptedState::Failed;
            found.message = format!("{} Overtone couldn't repair it: {err}", found.message);
        }
    }
    Ok(Some(found))
}

/// Moves a parked WAL out of Rekordbox's folder, keeping a copy among the
/// backups unless one of them has it already.
pub(crate) fn set_aside(
    path: &Path,
    folders: &SyncFolders,
    roots: &ProtectedRoots,
) -> Result<(), CoreError> {
    let parked = sidecar(path, PARKED);
    let Some(digest) = Digest::of_file(&parked)? else {
        return Ok(());
    };
    if backups_of(&digest, path, folders).is_empty() {
        overtone_fs::move_to_backups(roots, &parked, &backups_dir(folders))?;
    } else {
        overtone_fs::remove_guarded(roots, &parked)?;
    }
    Ok(())
}
