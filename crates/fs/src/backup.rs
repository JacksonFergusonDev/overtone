//! What a backup folder of DJ software files holds.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Digest, FsError};

/// File in a backup folder that describes the rest. Backups made before
/// Overtone could restore them don't have one.
pub const MANIFEST_NAME: &str = "overtone-backup.json";

/// Format of [`BackupManifest`]. A higher one was made by a newer Overtone.
pub const MANIFEST_VERSION: u32 = 1;

/// Describes a backup made before one write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupManifest {
    pub version: u32,
    /// Which files these are, such as `serato`. The restoring code decides
    /// from this and `target` where each one belongs, so a damaged or edited
    /// manifest can't send a file anywhere else.
    pub kind: String,
    /// What was written to, such as a `_Serato_` folder or a `master.db`.
    pub target: PathBuf,
    /// Unix milliseconds.
    pub made_at: i64,
    pub files: Vec<BackupEntry>,
}

/// One file before and after the write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupEntry {
    /// Its name in the backup folder.
    pub name: String,
    /// What the folder holds, or `None` when the file didn't exist yet.
    pub before: Option<Digest>,
    /// What the write left, or `None` when it removed the file.
    pub after: Option<Digest>,
}

impl BackupManifest {
    /// Reads the manifest in `folder`. `None` when there is none.
    pub fn read(folder: &Path) -> Result<Option<Self>, FsError> {
        let path = folder.join(MANIFEST_NAME);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(FsError::io(&path, err)),
        };
        let manifest: Self =
            serde_json::from_slice(&bytes).map_err(|_| FsError::Damaged { path: path.clone() })?;
        if manifest.version > MANIFEST_VERSION {
            return Err(FsError::io(
                &path,
                std::io::Error::other("this backup was made by a newer version of Overtone"),
            ));
        }
        Ok(Some(manifest))
    }

    pub fn entry(&self, name: &str) -> Option<&BackupEntry> {
        self.files.iter().find(|entry| entry.name == name)
    }

    /// Checks that `folder` still holds every file the manifest lists,
    /// unchanged.
    pub fn check(&self, folder: &Path) -> Result<(), FsError> {
        for entry in &self.files {
            let path = folder.join(&entry.name);
            // A name is one file in the folder, never a path out of it.
            if Path::new(&entry.name).file_name() != Some(entry.name.as_ref())
                || (entry.before.is_some() && Digest::of_file(&path)? != entry.before)
            {
                return Err(FsError::Damaged { path });
            }
        }
        Ok(())
    }
}
