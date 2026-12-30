//! Changing several files as one step that survives a crash.
//!
//! Replacing one file by renaming over it is atomic. DJ software keeps its
//! data in several files, though (a crate per vibe, a database and its
//! write-ahead log), and a crash between two renames leaves some old and
//! some new. A journaled write closes that gap:
//!
//! 1. Check every file still holds what the caller read.
//! 2. Copy the files into a backup folder and flush them.
//! 3. Write the new contents and then `journal.json` into a folder of the
//!    write's own, and flush them. From here the write is decided: whatever
//!    happens, both the old and the new version of every file are on disk.
//! 4. Replace the files one at a time, in the caller's order. Right before
//!    each one, check that the program that owns them is still closed and
//!    that no file changed, appeared, or disappeared.
//! 5. Check that once more, and note in the journal that the write is done.
//! 6. The caller records the result, then deletes the journal folder.
//!
//! A crash before step 3 ends leaves the files untouched. After it,
//! [`OpenWrite::settle`] finishes the write. When a replacement fails
//! without a crash (a full disk, say), the write is undone instead, and the
//! journal says so first, so a crash while undoing keeps undoing.
//!
//! Settling compares each file with every version the write could have left
//! there. Any other content means another program changed the file since, and
//! then nothing is touched. Running it twice, or being interrupted halfway,
//! ends in the same place. Once a write is noted as done, settling it
//! touches nothing, so what the program writes afterwards is its own.
//!
//! A program that opens the files between the last check and the replacement
//! (microseconds apart) isn't stopped by that check, but the next one sees
//! it. The write then ends as [`FsError::Unfinished`], never as a success.

mod backup;
mod lock;
mod settle;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::faults::point;
use crate::write::{parent_dir, sync_dir, sync_file};
use crate::{Digest, FileStamp, FsError};

pub use lock::{JournalLock, discard, pending};

const JOURNAL_FILE: &str = "journal.json";
const JOURNAL_VERSION: u32 = 1;
const LOCK_FILE: &str = "lock";

/// Fails, usually with [`FsError::InUse`], while the program that owns the
/// files is open.
pub type IdleCheck<'a> = &'a dyn Fn() -> Result<(), FsError>;

/// The contents a step leaves in a file.
#[derive(Debug, Clone)]
pub enum NewContent {
    Bytes(Vec<u8>),
    /// A copy of this file, taken when the write begins.
    CopyOf(PathBuf),
    /// The file is deleted.
    Absent,
}

/// One file a write concerns.
#[derive(Debug, Clone)]
pub struct WriteFile {
    pub path: PathBuf,
    /// Its name in the backup folder.
    pub backup_name: String,
    /// What the caller read there, or `None` for no file.
    pub expected: Option<Digest>,
    pub role: FileRole,
}

/// How a write treats a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    /// Changed by the write, or part of what decides whether it's safe.
    /// Settling refuses when it holds anything unexpected.
    Tracked,
    /// Only copied into the backup.
    BackupOnly,
    /// Rebuilt by its program, such as SQLite's `-shm`: it can be deleted
    /// whatever it holds, and undoing doesn't put it back. One that appears
    /// or changes during the write still shows that the program is open.
    Disposable,
}

/// A change to a set of files, to be made as one.
#[derive(Debug, Clone)]
pub struct WriteSet {
    /// Which files these are, such as `serato`. Kept in the backup.
    pub kind: String,
    /// What is written to, such as a `_Serato_` folder.
    pub target: PathBuf,
    /// The caller's own record, returned by [`OpenWrite::details`].
    pub details: serde_json::Value,
    pub files: Vec<WriteFile>,
    /// Replacements in the order they are made: an index into `files` and
    /// the new contents. A file may change more than once.
    pub steps: Vec<(usize, NewContent)>,
    /// Make a backup folder even when no file exists yet. It then records
    /// which files the write created.
    pub always_back_up: bool,
}

/// A version of a file, kept outside the file itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Version {
    pub(super) digest: Digest,
    pub(super) copy: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Slot {
    pub(super) path: PathBuf,
    pub(super) role: FileRole,
    /// Every version in order: before the write, then after each step that
    /// changes this file. `None` is no file.
    pub(super) versions: Vec<Option<Version>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Goal {
    Finish,
    Undo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Journal {
    pub(super) version: u32,
    pub(super) goal: Goal,
    /// Whether the goal is reached, so that later changes aren't its concern.
    #[serde(default)]
    pub(super) done: bool,
    pub(super) target: PathBuf,
    /// Unix milliseconds.
    pub(super) started_at: i64,
    /// The deepest folder that existed when the write began. When it's gone
    /// the drive isn't connected.
    pub(super) anchor: PathBuf,
    /// When that folder was created, to tell a drive from another with the
    /// same name.
    pub(super) anchor_created: Option<i64>,
    /// Folders the write creates, deepest first.
    pub(super) new_folders: Vec<PathBuf>,
    pub(super) backup_dir: Option<PathBuf>,
    pub(super) slots: Vec<Slot>,
    /// The slot each step changes, in order.
    pub(super) steps: Vec<usize>,
    pub(super) details: serde_json::Value,
}

impl Journal {
    /// Whether every index is in range and every step has its version.
    pub(super) fn is_sound(&self) -> bool {
        self.steps.iter().all(|slot| *slot < self.slots.len())
            && self.slots.iter().enumerate().all(|(index, slot)| {
                slot.versions.len() == 1 + self.steps.iter().filter(|s| **s == index).count()
            })
    }
}

/// How [`OpenWrite::settle`] left an interrupted write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// Every file holds the new version.
    Finished,
    /// Every file holds the version from before the write.
    Undone,
    /// This folder is missing, most likely because its drive isn't
    /// connected. Nothing was changed.
    Unavailable(PathBuf),
    /// This file holds something the write didn't put there. Nothing was
    /// changed.
    ChangedSince(PathBuf),
    /// A stored version is missing or damaged. Nothing was changed.
    Damaged(PathBuf),
}

/// An interrupted write found in the journal folder.
#[derive(Debug)]
pub enum Pending {
    Write(OpenWrite),
    /// Its journal can't be read, so nobody knows what it was changing.
    Unreadable {
        id: String,
        reason: String,
    },
}

impl Pending {
    pub fn id(&self) -> String {
        match self {
            Self::Write(write) => write.id(),
            Self::Unreadable { id, .. } => id.clone(),
        }
    }
}

/// A write that is decided but not finished: in progress, or interrupted.
#[derive(Debug)]
pub struct OpenWrite {
    pub(super) folder: PathBuf,
    /// Whether this process changed anything beside the journal.
    pub(super) touched: bool,
    pub(super) journal: Journal,
}

impl OpenWrite {
    pub fn id(&self) -> String {
        folder_name(&self.folder)
    }

    pub fn target(&self) -> &Path {
        &self.journal.target
    }

    /// Unix milliseconds.
    pub fn started_at(&self) -> i64 {
        self.journal.started_at
    }

    pub fn details(&self) -> &serde_json::Value {
        &self.journal.details
    }

    pub fn backup_dir(&self) -> Option<&Path> {
        self.journal.backup_dir.as_deref()
    }

    /// Whether every file was already in place when this was last saved.
    pub fn is_done(&self) -> bool {
        self.journal.done
    }

    /// Where a new version of `path` is written before it's renamed over it.
    pub(super) fn temporary_file(&self, path: &Path) -> PathBuf {
        path.with_file_name(format!(".overtone-{}.tmp", self.id()))
    }

    pub(super) fn remove_temporary_files(&self) {
        for slot in &self.journal.slots {
            let _ = std::fs::remove_file(self.temporary_file(&slot.path));
        }
    }

    pub(super) fn save(&self) -> Result<(), FsError> {
        let path = self.folder.join(JOURNAL_FILE);
        let temp = self.folder.join(format!("{JOURNAL_FILE}.tmp"));
        step(&path)?;
        write_json(&temp, &self.journal)?;
        step(&path)?;
        std::fs::rename(&temp, &path).map_err(|err| FsError::io(&path, err))?;
        step(&path)?;
        sync_dir(&self.folder);
        Ok(())
    }

    /// Forgets the write once its result is recorded.
    pub fn close(self) -> Result<(), FsError> {
        self.delete()
    }

    pub(super) fn delete(&self) -> Result<(), FsError> {
        self.remove_temporary_files();
        remove_write_folder(&self.folder)
    }
}

/// `journal.json` goes first: without it, the rest is only leftovers.
pub(super) fn remove_write_folder(folder: &Path) -> Result<(), FsError> {
    let path = folder.join(JOURNAL_FILE);
    step(&path)?;
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(FsError::io(&path, err)),
    }
    sync_dir(folder);
    step(folder)?;
    std::fs::remove_dir_all(folder).map_err(|err| FsError::io(folder, err))
}

pub(super) fn write_folders(dir: &Path) -> Result<Vec<PathBuf>, FsError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(FsError::io(dir, err)),
    };
    let mut folders = Vec::new();
    for entry in entries {
        let path = entry.map_err(|err| FsError::io(dir, err))?.path();
        if path.is_dir() {
            folders.push(path);
        }
    }
    folders.sort();
    Ok(folders)
}

/// The deepest folder every file's path shares with the target that exists
/// now, and the missing folders the write has to create, deepest first.
pub(super) fn anchor_of(set: &WriteSet) -> Result<(PathBuf, Vec<PathBuf>), FsError> {
    let start = if set.target.is_dir() {
        set.target.as_path()
    } else {
        parent_dir(&set.target)
    };
    let anchor = start
        .ancestors()
        .find(|dir| dir.is_dir())
        .ok_or_else(|| damaged(&set.target))?;
    let mut missing: Vec<PathBuf> = Vec::new();
    for file in &set.files {
        for dir in parent_dir(&file.path).ancestors() {
            if dir.is_dir() || missing.iter().any(|known| known == dir) {
                break;
            }
            missing.push(dir.to_path_buf());
        }
    }
    missing.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
    Ok((anchor.to_path_buf(), missing))
}

/// One place where a crash test can stop the write.
pub(super) fn step(path: &Path) -> Result<(), FsError> {
    point().map_err(|err| FsError::io(path, err))
}

pub(super) fn stamp(path: &Path) -> Result<Option<FileStamp>, FsError> {
    match FileStamp::of(path) {
        Ok(stamp) => Ok(Some(stamp)),
        Err(FsError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

pub(super) fn write_json(path: &Path, value: &impl Serialize) -> Result<(), FsError> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|err| FsError::io(path, err.into()))?;
    std::fs::write(path, bytes)
        .and_then(|()| sync_file(path))
        .map_err(|err| FsError::io(path, err))
}

pub(super) fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn millis(time: std::time::SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

pub(super) fn now_millis() -> i64 {
    millis(std::time::SystemTime::now())
}

pub(super) fn created(dir: &Path) -> Option<i64> {
    std::fs::metadata(dir).ok()?.created().ok().map(millis)
}

pub(super) fn changed(path: &Path) -> FsError {
    FsError::Changed {
        path: path.to_path_buf(),
    }
}

pub(super) fn damaged(path: &Path) -> FsError {
    FsError::Damaged {
        path: path.to_path_buf(),
    }
}

#[cfg(test)]
#[path = "../journal_tests.rs"]
mod tests;
