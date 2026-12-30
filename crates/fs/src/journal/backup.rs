//! Staging new file versions and saving pre-write backups for a journaled write.

use std::path::{Path, PathBuf};

use super::{NewContent, Slot, Version, WriteSet, changed, damaged, step, write_json};
use crate::backup::{BackupEntry, BackupManifest, MANIFEST_NAME, MANIFEST_VERSION};
use crate::write::{clone_or_copy, sync_dir, sync_file, timestamp_folder_name, unique_path};
use crate::{Digest, FsError, ProtectedRoots};

/// Writes the new versions into the journal folder and the old ones into
/// a backup folder, and flushes both.
pub(super) fn store(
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
