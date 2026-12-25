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

use std::fs::{File, TryLockError};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::backup::{BackupEntry, BackupManifest, MANIFEST_NAME, MANIFEST_VERSION};
use crate::faults::{point, window};
use crate::write::{
    clone_or_copy, parent_dir, sync_dir, sync_file, timestamp_folder_name, unique_path,
};
use crate::{Digest, FileStamp, FsError, ProtectedRoots};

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
struct Version {
    digest: Digest,
    copy: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Slot {
    path: PathBuf,
    role: FileRole,
    /// Every version in order: before the write, then after each step that
    /// changes this file. `None` is no file.
    versions: Vec<Option<Version>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Goal {
    Finish,
    Undo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Journal {
    version: u32,
    goal: Goal,
    /// Whether the goal is reached, so that later changes aren't its concern.
    #[serde(default)]
    done: bool,
    target: PathBuf,
    /// Unix milliseconds.
    started_at: i64,
    /// The deepest folder that existed when the write began. When it's gone
    /// the drive isn't connected.
    anchor: PathBuf,
    /// When that folder was created, to tell a drive from another with the
    /// same name.
    anchor_created: Option<i64>,
    /// Folders the write creates, deepest first.
    new_folders: Vec<PathBuf>,
    backup_dir: Option<PathBuf>,
    slots: Vec<Slot>,
    /// The slot each step changes, in order.
    steps: Vec<usize>,
    details: serde_json::Value,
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

/// Writes the new versions into the journal folder and the old ones into
/// a backup folder, and flushes both.
fn store(
    roots: &ProtectedRoots,
    backups_dir: &Path,
    set: &WriteSet,
    folder: &Path,
    started_at: i64,
) -> Result<(Option<PathBuf>, Vec<Slot>), FsError> {
    let mut after: Vec<Vec<Option<Version>>> = vec![Vec::new(); set.files.len()];
    for (number, (file, content)) in set.steps.iter().enumerate() {
        let copy = folder.join(number.to_string());
        step(&copy)?;
        match content {
            NewContent::Absent => {
                after[*file].push(None);
                continue;
            }
            NewContent::Bytes(bytes) => {
                std::fs::write(&copy, bytes).map_err(|err| FsError::io(&copy, err))?;
            }
            NewContent::CopyOf(source) => {
                clone_or_copy(source, &copy).map_err(|err| FsError::io(source, err))?;
            }
        }
        sync_file(&copy).map_err(|err| FsError::io(&copy, err))?;
        let digest = Digest::of_file(&copy)?.ok_or_else(|| damaged(&copy))?;
        after[*file].push(Some(Version { digest, copy }));
    }
    sync_dir(folder);

    let exists = set.files.iter().any(|file| file.expected.is_some());
    let backup_dir = if exists || set.always_back_up {
        Some(back_up(roots, backups_dir, set, &after, started_at)?)
    } else {
        None
    };
    let slots = set
        .files
        .iter()
        .zip(after)
        .map(|(file, after)| {
            let before = match (&file.expected, &backup_dir) {
                (Some(digest), Some(dir)) => Some(Version {
                    digest: digest.clone(),
                    copy: dir.join(&file.backup_name),
                }),
                _ => None,
            };
            Slot {
                path: file.path.clone(),
                role: file.role,
                versions: std::iter::once(before).chain(after).collect(),
            }
        })
        .collect();
    Ok((backup_dir, slots))
}

/// Copies every file that exists into a new timestamped folder, checks the
/// copies, and describes them in a manifest.
fn back_up(
    roots: &ProtectedRoots,
    backups_dir: &Path,
    set: &WriteSet,
    after: &[Vec<Option<Version>>],
    made_at: i64,
) -> Result<PathBuf, FsError> {
    let folder =
        unique_path(&backups_dir.join(timestamp_folder_name(std::time::SystemTime::now())));
    roots.check(&folder)?;
    std::fs::create_dir_all(&folder).map_err(|err| FsError::io(&folder, err))?;
    let mut entries = Vec::new();
    for (file, after) in set.files.iter().zip(after) {
        let copy = folder.join(&file.backup_name);
        if file.expected.is_some() {
            step(&copy)?;
            clone_or_copy(&file.path, &copy).map_err(|err| FsError::io(&file.path, err))?;
            sync_file(&copy).map_err(|err| FsError::io(&copy, err))?;
            if Digest::of_file(&copy)? != file.expected {
                return Err(changed(&file.path));
            }
        }
        entries.push(BackupEntry {
            name: file.backup_name.clone(),
            before: file.expected.clone(),
            after: match after.last() {
                Some(version) => version.as_ref().map(|version| version.digest.clone()),
                None => file.expected.clone(),
            },
        });
    }
    let manifest = BackupManifest {
        version: MANIFEST_VERSION,
        kind: set.kind.clone(),
        target: set.target.clone(),
        made_at,
        files: entries,
    };
    let path = folder.join(MANIFEST_NAME);
    step(&path)?;
    write_json(&path, &manifest)?;
    sync_dir(&folder);
    sync_dir(backups_dir);
    Ok(folder)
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

impl Journal {
    /// Whether every index is in range and every step has its version.
    fn is_sound(&self) -> bool {
        self.steps.iter().all(|slot| *slot < self.slots.len())
            && self.slots.iter().enumerate().all(|(index, slot)| {
                slot.versions.len() == 1 + self.steps.iter().filter(|s| **s == index).count()
            })
    }
}

/// A write that is decided but not finished: in progress, or interrupted.
#[derive(Debug)]
pub struct OpenWrite {
    folder: PathBuf,
    /// Whether this process changed anything beside the journal.
    touched: bool,
    journal: Journal,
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

    /// Makes the replacements. If one fails, puts back the ones before it
    /// and returns the error with every file as it was. When that fails too,
    /// returns [`FsError::Unfinished`] and leaves the journal for
    /// [`Self::settle`]. The same goes when the program that owns the files
    /// opened or wrote to them partway, since putting files back under it
    /// would do more damage.
    pub fn apply(&mut self, roots: &ProtectedRoots, idle: IdleCheck<'_>) -> Result<(), FsError> {
        // Settling reports these before it changes anything.
        let refusal = match self.settle(roots, idle) {
            Ok(Settled::Finished) => return Ok(()),
            Ok(Settled::ChangedSince(path)) => changed(&path),
            Ok(Settled::Unavailable(path) | Settled::Damaged(path)) => damaged(&path),
            Ok(Settled::Undone) => changed(&self.journal.target),
            Err(err) if !self.touched => err,
            Err(err @ (FsError::InUse(_) | FsError::Changed { .. })) => {
                return Err(FsError::Unfinished(Box::new(err)));
            }
            Err(err) => return Err(self.undo(roots, idle, err)),
        };
        match self.delete() {
            Ok(()) => Err(refusal),
            Err(_) => Err(FsError::Unfinished(Box::new(refusal))),
        }
    }

    /// Puts back what a failed [`Self::apply`] had replaced, and returns the
    /// error to report.
    fn undo(&mut self, roots: &ProtectedRoots, idle: IdleCheck<'_>, failure: FsError) -> FsError {
        self.journal.goal = Goal::Undo;
        self.journal.done = false;
        let undone = self.save().and_then(|()| self.settle(roots, idle));
        if matches!(undone, Ok(Settled::Undone)) && self.delete().is_ok() {
            return failure;
        }
        FsError::Unfinished(Box::new(failure))
    }

    /// Finishes the write, or undoes it if undoing had begun. Changes
    /// nothing unless every file holds one of the versions this write knows.
    /// The journal stays until [`Self::close`].
    pub fn settle(
        &mut self,
        roots: &ProtectedRoots,
        idle: IdleCheck<'_>,
    ) -> Result<Settled, FsError> {
        let reached = match self.journal.goal {
            Goal::Finish => Settled::Finished,
            Goal::Undo => Settled::Undone,
        };
        if self.journal.done {
            return Ok(reached);
        }
        let journal = &self.journal;
        for slot in &journal.slots {
            roots.check(&slot.path)?;
        }
        idle()?;
        if !journal.anchor.is_dir() {
            return Ok(Settled::Unavailable(journal.anchor.clone()));
        }
        let mut live = match self.read_live()? {
            Ok(live) => live,
            Err(settled) => return Ok(settled),
        };
        self.remove_temporary_files();
        let journal = &self.journal;

        // The version each step leaves in its file.
        let mut counts = vec![0; journal.slots.len()];
        let steps: Vec<(usize, usize)> = journal
            .steps
            .iter()
            .map(|slot| {
                counts[*slot] += 1;
                (*slot, counts[*slot])
            })
            .collect();
        // (slot, version it holds afterwards)
        let moves: Vec<(usize, usize)> = match journal.goal {
            Goal::Finish => steps
                .into_iter()
                .filter(|(slot, version)| live[*slot].version < *version)
                .collect(),
            Goal::Undo => steps
                .into_iter()
                .rev()
                .filter(|(slot, version)| live[*slot].version >= *version)
                .filter(|(slot, _)| journal.slots[*slot].role != FileRole::Disposable)
                .map(|(slot, version)| (slot, version - 1))
                .collect(),
        };
        for (slot, version) in &moves {
            if let Some(version) = &journal.slots[*slot].versions[*version]
                && Digest::of_file(&version.copy)?.as_ref() != Some(&version.digest)
            {
                return Ok(Settled::Damaged(version.copy.clone()));
            }
        }
        for (slot, version) in moves {
            self.put(slot, version, &mut live, idle)?;
        }
        // The program may have opened the files just as the last one was
        // replaced, or in between. Then this isn't a success.
        self.still_alone(&live, idle)?;
        if self.journal.goal == Goal::Undo {
            for folder in &self.journal.new_folders {
                // Only succeeds when it's empty.
                let _ = std::fs::remove_dir(folder);
            }
        }
        self.journal.done = true;
        self.save()?;
        Ok(reached)
    }

    /// Fails when the program that owns the files is open, or when a file
    /// isn't as Overtone last saw it.
    fn still_alone(&self, live: &[Live], idle: IdleCheck<'_>) -> Result<(), FsError> {
        idle()?;
        for (slot, live) in self.journal.slots.iter().zip(live) {
            if slot.role != FileRole::BackupOnly && stamp(&slot.path)? != live.stamp {
                return Err(changed(&slot.path));
            }
        }
        Ok(())
    }

    /// Finds which version each file holds, or why settling can't go on.
    fn read_live(&self) -> Result<Result<Vec<Live>, Settled>, FsError> {
        let journal = &self.journal;
        let mut all = Vec::new();
        // The fewest changes each file can have had. Where a step leaves the
        // contents it found, this is less than the version.
        let mut least = Vec::new();
        // Whether some file proves this is the folder the write began in.
        let mut recognized = false;
        for slot in &journal.slots {
            let stamp = stamp(&slot.path)?;
            let digest = match slot.role {
                FileRole::Tracked => Digest::of_file(&slot.path)?,
                FileRole::BackupOnly | FileRole::Disposable => None,
            };
            let holds = |version: &Option<Version>| match slot.role {
                FileRole::Tracked => version.as_ref().map(|v| &v.digest) == digest.as_ref(),
                FileRole::BackupOnly => true,
                FileRole::Disposable => version.is_some() == stamp.is_some(),
            };
            let found = match journal.goal {
                Goal::Finish => slot.versions.iter().rposition(holds),
                Goal::Undo => slot.versions.iter().position(holds),
            };
            let version = match found {
                Some(version) => version,
                // One that appeared since is as disposable as the old one.
                None if slot.role == FileRole::Disposable => 0,
                None => return Ok(Err(Settled::ChangedSince(slot.path.clone()))),
            };
            recognized |= digest.is_some();
            least.push(slot.versions.iter().position(holds).unwrap_or(0));
            all.push(Live { version, stamp });
        }
        for (index, slot) in journal.slots.iter().enumerate() {
            if slot.role == FileRole::Disposable
                && all[index].stamp.is_some()
                && self.is_foreign(index, &least)?
            {
                return Ok(Err(Settled::ChangedSince(slot.path.clone())));
            }
        }
        if !recognized && created(&journal.anchor) != journal.anchor_created {
            return Ok(Err(Settled::ChangedSince(journal.anchor.clone())));
        }
        Ok(Ok(all))
    }

    /// Whether a disposable file that is there now came from the program
    /// opening its data, rather than being the one from before the write.
    fn is_foreign(&self, index: usize, least: &[usize]) -> Result<bool, FsError> {
        let slot = &self.journal.slots[index];
        let Some(before) = &slot.versions[0] else {
            return Ok(true);
        };
        if Digest::of_file(&slot.path)?.as_ref() != Some(&before.digest) {
            return Ok(true);
        }
        // It's deleted before the later steps, so it came back if one of
        // those was made.
        let mut counts = vec![0; self.journal.slots.len()];
        let mut deleted = false;
        for step in &self.journal.steps {
            counts[*step] += 1;
            if deleted && *step != index && least[*step] >= counts[*step] {
                return Ok(true);
            }
            deleted |= *step == index;
        }
        Ok(false)
    }

    /// Puts one version of a file in place.
    fn put(
        &mut self,
        slot: usize,
        version: usize,
        live: &mut [Live],
        idle: IdleCheck<'_>,
    ) -> Result<(), FsError> {
        let Slot { path, versions, .. } = &self.journal.slots[slot];
        let dir = parent_dir(path);
        let placed = match &versions[version] {
            None => {
                step(path)?;
                self.still_alone(live, idle)?;
                self.touched = true;
                window();
                match std::fs::remove_file(path) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(FsError::io(path, err)),
                }
                None
            }
            Some(stored) => {
                step(path)?;
                if !dir.is_dir() {
                    self.touched = true;
                    std::fs::create_dir_all(dir).map_err(|err| FsError::io(dir, err))?;
                    sync_dir(parent_dir(dir));
                }
                let temp = self.temporary_file(path);
                fill(&stored.copy, &temp, path)?;
                let placed = stamp(&temp)?;
                step(path)?;
                self.still_alone(live, idle)?;
                self.touched = true;
                window();
                std::fs::rename(&temp, path).map_err(|err| FsError::io(path, err))?;
                placed
            }
        };
        step(path)?;
        sync_dir(dir);
        // What Overtone put there, not what is there now, so that the next
        // check sees a change made right after.
        live[slot] = Live {
            version,
            stamp: placed,
        };
        Ok(())
    }

    /// Where a new version of `path` is written before it's renamed over it.
    fn temporary_file(&self, path: &Path) -> PathBuf {
        path.with_file_name(format!(".overtone-{}.tmp", self.id()))
    }

    fn remove_temporary_files(&self) {
        for slot in &self.journal.slots {
            let _ = std::fs::remove_file(self.temporary_file(&slot.path));
        }
    }

    fn save(&self) -> Result<(), FsError> {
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

    fn delete(&self) -> Result<(), FsError> {
        self.remove_temporary_files();
        remove_write_folder(&self.folder)
    }
}

/// What a file held when settling looked.
struct Live {
    version: usize,
    /// Checked again right before the file is replaced.
    stamp: Option<FileStamp>,
}

/// Copies `from` to `temp`, with the permissions `path` has now (or those of
/// `from` when it's gone), and flushes it.
fn fill(from: &Path, temp: &Path, path: &Path) -> Result<(), FsError> {
    let source = File::open(from).map_err(|err| FsError::io(from, err))?;
    let mut dest = File::create(temp).map_err(|err| FsError::io(temp, err))?;
    let metadata = source.metadata().map_err(|err| FsError::io(from, err))?;
    std::io::copy(&mut (&source).take(metadata.len() / 2), &mut dest)
        .map_err(|err| FsError::io(temp, err))?;
    step(temp)?;
    std::io::copy(&mut &source, &mut dest).map_err(|err| FsError::io(temp, err))?;
    let permissions = std::fs::metadata(path).map_or(metadata.permissions(), |m| m.permissions());
    std::fs::set_permissions(temp, permissions).map_err(|err| FsError::io(temp, err))?;
    drop(dest);
    sync_file(temp).map_err(|err| FsError::io(temp, err))
}

/// `journal.json` goes first: without it, the rest is only leftovers.
fn remove_write_folder(folder: &Path) -> Result<(), FsError> {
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

fn write_folders(dir: &Path) -> Result<Vec<PathBuf>, FsError> {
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
fn anchor_of(set: &WriteSet) -> Result<(PathBuf, Vec<PathBuf>), FsError> {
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
fn step(path: &Path) -> Result<(), FsError> {
    point().map_err(|err| FsError::io(path, err))
}

fn stamp(path: &Path) -> Result<Option<FileStamp>, FsError> {
    match FileStamp::of(path) {
        Ok(stamp) => Ok(Some(stamp)),
        Err(FsError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), FsError> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|err| FsError::io(path, err.into()))?;
    std::fs::write(path, bytes)
        .and_then(|()| sync_file(path))
        .map_err(|err| FsError::io(path, err))
}

fn folder_name(folder: &Path) -> String {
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

fn now_millis() -> i64 {
    millis(std::time::SystemTime::now())
}

fn created(dir: &Path) -> Option<i64> {
    std::fs::metadata(dir).ok()?.created().ok().map(millis)
}

fn changed(path: &Path) -> FsError {
    FsError::Changed {
        path: path.to_path_buf(),
    }
}

fn damaged(path: &Path) -> FsError {
    FsError::Damaged {
        path: path.to_path_buf(),
    }
}

#[cfg(test)]
#[path = "journal_tests.rs"]
mod tests;
