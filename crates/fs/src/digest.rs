//! Content fingerprints, to tell exactly which version of a file is on disk.

use std::fs::File;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::FsError;

/// A file's length and BLAKE3 hash. Unlike a modification time, it still
/// means the same after a crash, a copy, or a drive that was unplugged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Digest {
    pub len: u64,
    pub blake3: String,
}

impl Digest {
    pub fn of_bytes(bytes: &[u8]) -> Self {
        Self {
            len: bytes.len() as u64,
            blake3: blake3::hash(bytes).to_hex().to_string(),
        }
    }

    /// The digest of the file at `path`, or `None` when nothing is there.
    pub fn of_file(path: &Path) -> Result<Option<Self>, FsError> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(FsError::io(path, err)),
        };
        let mut hasher = blake3::Hasher::new();
        hasher
            .update_reader(file)
            .map_err(|err| FsError::io(path, err))?;
        Ok(Some(Self {
            len: hasher.count(),
            blake3: hasher.finalize().to_hex().to_string(),
        }))
    }
}
