//! Applying, undoing, and crash-recovering (settling) a journaled write.

use std::fs::File;
use std::path::Path;

use super::{
    FileRole, Goal, IdleCheck, OpenWrite, Settled, Slot, Version, changed, created, damaged, stamp,
    step,
};
use crate::faults::window;
use crate::write::{parent_dir, sync_dir, sync_file};
use crate::{Digest, FileStamp, FsError, ProtectedRoots};

/// What a file held when settling looked.
struct Live {
    version: usize,
    /// Checked again right before the file is replaced.
    stamp: Option<FileStamp>,
}

impl OpenWrite {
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
}

/// Copies `from` to `temp`, with the permissions `path` has now (or those of
/// `from` when it's gone), and flushes it.
fn fill(from: &Path, temp: &Path, path: &Path) -> Result<(), FsError> {
    let source = File::open(from).map_err(|err| FsError::io(from, err))?;
    let mut dest = File::create(temp).map_err(|err| FsError::io(temp, err))?;
    let metadata = source.metadata().map_err(|err| FsError::io(from, err))?;
    #[cfg(any(test, feature = "fault-injection"))]
    {
        use std::io::Read as _;
        std::io::copy(&mut (&source).take(metadata.len() / 2), &mut dest)
            .map_err(|err| FsError::io(temp, err))?;
        step(temp)?;
        std::io::copy(&mut &source, &mut dest).map_err(|err| FsError::io(temp, err))?;
    }
    #[cfg(not(any(test, feature = "fault-injection")))]
    {
        std::io::copy(&mut &source, &mut dest).map_err(|err| FsError::io(temp, err))?;
    }
    let permissions = std::fs::metadata(path).map_or(metadata.permissions(), |m| m.permissions());
    std::fs::set_permissions(temp, permissions).map_err(|err| FsError::io(temp, err))?;
    drop(dest);
    sync_file(temp).map_err(|err| FsError::io(temp, err))
}
