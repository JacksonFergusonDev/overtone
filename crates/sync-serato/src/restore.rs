//! Planning how to put a backup of Overtone's crates back.
//!
//! Restoring returns the crates under Overtone's root crate to how they were
//! before the sync the backup was made for:
//!
//! - A crate in the backup is written back, whether it was changed or
//!   deleted since.
//! - A crate that isn't in the backup didn't exist then, so it is deleted.
//!   Backups made by older versions hold only the crates that sync changed;
//!   for those, only the crates it created are deleted, and the rest stay.
//! - Crates outside the root crate are never read or written.
//! - `neworder.pref` also lists your own crates. Their lines stay as they are
//!   now, and only the root crate's lines go back. When yours haven't
//!   changed, that gives the backed-up file byte for byte.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use overtone_fs::Digest;
use overtone_fs::backup::BackupManifest;
use overtone_fs::journal::{FileRole, NewContent, WriteFile, WriteSet};

use crate::SeratoError;
use crate::apply::WRITE_KIND;
use crate::codec::CrateFile;
use crate::names::{CRATE_EXTENSION, name_key, parse_crate_filename, parse_crate_name};
use crate::neworder::NewOrder;
use crate::paths::subcrates_dir;
use crate::plan::{NEWORDER_FILE, list_existing};

/// What a backup says the crates were like.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrateBackup {
    /// Contents of each crate file by file name, `None` when it didn't exist.
    pub crates: BTreeMap<String, Option<Vec<u8>>>,
    /// Whether `crates` lists every crate there was under the root crate.
    pub complete: bool,
    pub neworder: Option<Vec<u8>>,
}

impl CrateBackup {
    /// Reads a backup folder with a manifest, checking that every file is
    /// still what was backed up.
    pub fn read(folder: &Path, manifest: &BackupManifest) -> Result<Self, SeratoError> {
        manifest.check(folder)?;
        let mut backup = Self {
            complete: true,
            ..Self::default()
        };
        for entry in &manifest.files {
            let contents = match entry.before {
                Some(_) => Some(std::fs::read(folder.join(&entry.name))?),
                None => None,
            };
            if entry.name == NEWORDER_FILE {
                backup.neworder = contents;
            } else {
                backup.crates.insert(entry.name.clone(), contents);
            }
        }
        Ok(backup)
    }
}

/// What restoring does to one crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrateChange {
    /// It was deleted since, and comes back.
    BringBack,
    /// Its contents change.
    Replace,
    /// It didn't exist then, so it's deleted.
    Remove,
}

/// One crate a restore changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredCrate {
    pub filename: String,
    pub change: CrateChange,
    /// Tracks in it now and after restoring, where the file can be read.
    pub tracks_now: Option<usize>,
    pub tracks_after: Option<usize>,
}

/// What restoring a backup would change.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeratoRestorePlan {
    pub crates: Vec<RestoredCrate>,
    pub unchanged: usize,
    pub neworder_changed: bool,
}

/// A planned restore: what to show, and the write that does it (`None` when
/// everything already matches).
#[derive(Debug, Clone)]
pub struct SeratoRestore {
    pub plan: SeratoRestorePlan,
    pub write: Option<WriteSet>,
}

fn track_count(bytes: Option<&Vec<u8>>) -> Option<usize> {
    CrateFile::parse(bytes?)
        .and_then(|file| file.track_paths())
        .ok()
        .map(|tracks| tracks.len())
}

/// Whether a crate name is the root crate or below it.
fn is_owned(name: &str, root_key: &str) -> bool {
    parse_crate_name(name)
        .and_then(|segments| segments.into_iter().next())
        .is_some_and(|first| name_key(&first) == root_key)
}

fn stem(filename: &str) -> &str {
    filename.strip_suffix(CRATE_EXTENSION).unwrap_or(filename)
}

/// Plans restoring `backup` into `serato_dir`. Nothing is written.
pub fn plan_restore(
    serato_dir: &Path,
    root_name: &str,
    backup: &CrateBackup,
) -> Result<SeratoRestore, SeratoError> {
    let root_key = name_key(root_name);
    for filename in backup.crates.keys() {
        if parse_crate_filename(filename).is_none()
            || filename.contains(['/', '\\'])
            || !is_owned(stem(filename), &root_key)
        {
            return Err(SeratoError::InvalidName(format!(
                "the backup lists {filename:?}, which isn't one of the crates under {root_name}, so nothing was restored"
            )));
        }
    }
    let dir = subcrates_dir(serato_dir);
    let existing: BTreeMap<String, String> = list_existing(&dir)?
        .into_iter()
        .filter(|(_, entry)| {
            entry
                .segments
                .first()
                .is_some_and(|first| name_key(first) == root_key)
        })
        .map(|(key, entry)| (key, entry.filename))
        .collect();

    // Name key to (file name on disk or in the backup, contents to have).
    let mut wanted: BTreeMap<String, (String, Option<&Vec<u8>>)> = BTreeMap::new();
    for (filename, contents) in &backup.crates {
        let key = name_key(stem(filename));
        let name = existing.get(&key).unwrap_or(filename).clone();
        wanted.insert(key, (name, contents.as_ref()));
    }
    if backup.complete {
        for (key, filename) in &existing {
            wanted
                .entry(key.clone())
                .or_insert_with(|| (filename.clone(), None));
        }
    }

    let mut plan = SeratoRestorePlan::default();
    let mut files = Vec::new();
    let mut steps = Vec::new();
    let mut deletions = Vec::new();
    // Everything under the root crate goes into the backup made first, so
    // the restore can itself be undone.
    let mut all: Vec<(&String, &String)> = existing.iter().collect();
    let missing: Vec<(&String, &String)> = wanted
        .iter()
        .filter(|(key, _)| !existing.contains_key(*key))
        .map(|(key, (name, _))| (key, name))
        .collect();
    all.extend(missing);
    all.sort();
    for (key, filename) in all {
        let path = dir.join(filename);
        let now = existing
            .contains_key(key)
            .then(|| std::fs::read(&path))
            .transpose()?;
        let after = match wanted.get(key) {
            Some((_, contents)) => *contents,
            None => now.as_ref(),
        };
        let change = match (&now, after) {
            (now, after) if now.as_ref() == after => None,
            (None, Some(_)) => Some(CrateChange::BringBack),
            (_, None) => Some(CrateChange::Remove),
            _ => Some(CrateChange::Replace),
        };
        if now.is_none() && change.is_none() {
            continue;
        }
        let index = files.len();
        files.push(WriteFile {
            path,
            backup_name: filename.clone(),
            expected: now.as_deref().map(Digest::of_bytes),
            role: if change.is_some() {
                FileRole::Tracked
            } else {
                FileRole::BackupOnly
            },
        });
        let Some(change) = change else {
            plan.unchanged += 1;
            continue;
        };
        match after {
            Some(bytes) => steps.push((index, NewContent::Bytes(bytes.clone()))),
            None => deletions.push((index, NewContent::Absent)),
        }
        plan.crates.push(RestoredCrate {
            filename: filename.clone(),
            change,
            tracks_now: track_count(now.as_ref()),
            tracks_after: track_count(after),
        });
    }

    let path = serato_dir.join(NEWORDER_FILE);
    let order = match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err.into()),
    };
    // Overtone never creates the file, so a missing one stays missing.
    if let Some(now) = order {
        let removed: HashSet<String> = plan
            .crates
            .iter()
            .filter(|restored| restored.change == CrateChange::Remove)
            .map(|restored| name_key(stem(&restored.filename)))
            .collect();
        let after = restored_order(&now, backup, &root_key, &removed);
        let changed = after.filter(|after| *after != now);
        plan.neworder_changed = changed.is_some();
        files.push(WriteFile {
            path,
            backup_name: NEWORDER_FILE.to_owned(),
            expected: Some(Digest::of_bytes(&now)),
            role: if changed.is_some() {
                FileRole::Tracked
            } else {
                FileRole::BackupOnly
            },
        });
        steps.extend(changed.map(|bytes| (files.len() - 1, NewContent::Bytes(bytes))));
    }
    steps.append(&mut deletions);
    let write = (!steps.is_empty()).then(|| WriteSet {
        kind: WRITE_KIND.to_owned(),
        target: serato_dir.to_path_buf(),
        details: serde_json::Value::Null,
        files,
        steps,
        always_back_up: true,
    });
    Ok(SeratoRestore { plan, write })
}

/// `neworder.pref` after a restore, or `None` to leave it alone because it
/// can't be read.
fn restored_order(
    now: &[u8],
    backup: &CrateBackup,
    root_key: &str,
    removed: &HashSet<String>,
) -> Option<Vec<u8>> {
    let mut order = NewOrder::parse(now).ok()?;
    let listed: Vec<String> = order.crates().into_iter().map(str::to_owned).collect();
    let Some(old) = backup
        .neworder
        .as_deref()
        .and_then(|bytes| NewOrder::parse(bytes).ok())
    else {
        // The backup doesn't say, so only drop the crates that go.
        for name in &listed {
            if removed.contains(&name_key(name)) {
                order.remove(name);
            }
        }
        return Some(order.to_bytes());
    };
    let own = |names: &[&str]| -> Vec<String> {
        names
            .iter()
            .filter(|name| !is_owned(name, root_key))
            .map(|name| (*name).to_owned())
            .collect()
    };
    if own(&order.crates()) == own(&old.crates()) {
        order = old;
    } else {
        for name in listed.iter().filter(|name| is_owned(name, root_key)) {
            order.remove(name);
        }
        for name in old.crates() {
            if is_owned(name, root_key) {
                order.insert(name);
            }
        }
    }
    if !backup.complete {
        // Crates the backup doesn't mention stay, so they stay listed.
        for name in &listed {
            if is_owned(name, root_key) && !removed.contains(&name_key(name)) {
                order.insert(name);
            }
        }
    }
    Some(order.to_bytes())
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
