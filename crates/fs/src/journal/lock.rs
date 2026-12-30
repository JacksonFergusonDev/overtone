//! Journal directory locking, pending write discovery, and discarding.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

use super::backup::store;
use super::{
    Goal, JOURNAL_FILE, JOURNAL_VERSION, Journal, LOCK_FILE, OpenWrite, Pending, WriteSet,
    anchor_of, changed, created, folder_name, now_millis, remove_write_folder, write_folders,
};
use crate::write::{sync_dir, timestamp_folder_name, unique_path};
use crate::{Digest, FsError, ProtectedRoots};

/// Held while a process writes or recovers, so another Overtone never
/// recovers a write that is still running. The system releases it when the
/// process ends, however it ends.
#[derive(Debug)]
pub struct JournalLock {
    dir: PathBuf,
    _file: File,
}

impl JournalLock {
    /// Locks the journal folder `dir`, creating it. Fails with
    /// [`FsError::Busy`] when another process or thread holds it.
    pub fn acquire(roots: &ProtectedRoots, dir: &Path) -> Result<Self, FsError> {
        roots.check(dir)?;
        std::fs::create_dir_all(dir).map_err(|err| FsError::io(dir, err))?;
        let path = dir.join(LOCK_FILE);
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|err| FsError::io(&path, err))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(FsError::Busy),
            // A disk that can't lock files: go on, as Overtone always did.
            Err(TryLockError::Error(err)) if err.kind() == std::io::ErrorKind::Unsupported => {}
            Err(TryLockError::Error(err)) => return Err(FsError::io(&path, err)),
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            _file: file,
        })
    }

    /// Every interrupted write, oldest first. Folders of writes that never
    /// got as far as changing anything are deleted.
    pub fn pending(&self) -> Result<Vec<Pending>, FsError> {
        for folder in write_folders(&self.dir)? {
            if !folder.join(JOURNAL_FILE).exists() {
                std::fs::remove_dir_all(&folder).map_err(|err| FsError::io(&folder, err))?;
            }
        }
        pending(&self.dir)
    }

    /// Checks, backs up, and stores a write, up to the point where it is
    /// decided. [`OpenWrite::apply`] then makes it.
    pub fn begin(
        &self,
        roots: &ProtectedRoots,
        backups_dir: &Path,
        set: WriteSet,
    ) -> Result<OpenWrite, FsError> {
        roots.check(backups_dir)?;
        for file in &set.files {
            roots.check(&file.path)?;
        }
        for file in &set.files {
            if Digest::of_file(&file.path)? != file.expected {
                return Err(changed(&file.path));
            }
        }
        let started_at = now_millis();
        let (anchor, new_folders) = anchor_of(&set)?;
        let name = unique_path(
            &self
                .dir
                .join(timestamp_folder_name(std::time::SystemTime::now())),
        );
        std::fs::create_dir(&name).map_err(|err| FsError::io(&name, err))?;
        let stored = store(roots, backups_dir, &set, &name, started_at);
        let (backup_dir, slots) = match stored {
            Ok(stored) => stored,
            Err(err) => {
                let _ = std::fs::remove_dir_all(&name);
                return Err(err);
            }
        };
        let write = OpenWrite {
            folder: name,
            touched: false,
            journal: Journal {
                version: JOURNAL_VERSION,
                goal: Goal::Finish,
                done: false,
                target: set.target,
                started_at,
                anchor_created: created(&anchor),
                anchor,
                new_folders,
                backup_dir,
                slots,
                steps: set.steps.iter().map(|(file, _)| *file).collect(),
                details: set.details,
            },
        };
        if let Err(err) = write.save() {
            let _ = std::fs::remove_dir_all(&write.folder);
            return Err(err);
        }
        sync_dir(&self.dir);
        Ok(write)
    }
}

/// Lists interrupted writes in the journal folder `dir` without changing
/// anything. Without [`JournalLock`], one may still be running.
pub fn pending(dir: &Path) -> Result<Vec<Pending>, FsError> {
    let mut found = Vec::new();
    for folder in write_folders(dir)? {
        let path = folder.join(JOURNAL_FILE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(FsError::io(&path, err)),
        };
        let unreadable = |reason: String| Pending::Unreadable {
            id: folder_name(&folder),
            reason,
        };
        found.push(match serde_json::from_slice::<Journal>(&bytes) {
            Ok(journal) if journal.version > JOURNAL_VERSION => {
                unreadable("it was made by a newer version of Overtone".into())
            }
            Ok(journal) if !journal.is_sound() => unreadable("its steps don't add up".into()),
            Ok(journal) => Pending::Write(OpenWrite {
                folder,
                touched: false,
                journal,
            }),
            Err(err) => unreadable(err.to_string()),
        });
    }
    Ok(found)
}

/// Forgets the interrupted write `id`, leaving every file as it is now.
/// Returns whether there was one.
pub fn discard(lock: &JournalLock, roots: &ProtectedRoots, id: &str) -> Result<bool, FsError> {
    for pending in pending(&lock.dir)? {
        if pending.id() != id {
            continue;
        }
        match pending {
            Pending::Write(write) => {
                for slot in &write.journal.slots {
                    roots.check(&slot.path)?;
                }
                write.delete()?;
            }
            Pending::Unreadable { id, .. } => remove_write_folder(&lock.dir.join(id))?,
        }
        return Ok(true);
    }
    Ok(false)
}
