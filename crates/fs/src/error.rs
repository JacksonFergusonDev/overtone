use std::path::PathBuf;

use thiserror::Error;

/// Errors from guarded file operations.
#[derive(Debug, Error)]
pub enum FsError {
    #[error("refusing to write {path}: it is inside protected folder {root}")]
    Protected { path: PathBuf, root: PathBuf },
    #[error("{path} changed while Overtone was writing to it, so nothing was written; try again")]
    Changed { path: PathBuf },
    #[error(
        "another Overtone window or command is writing to your DJ software; try again when it finishes"
    )]
    Busy,
    /// The program that owns the files is open, or opened partway.
    #[error("{0}")]
    InUse(String),
    /// A write that stopped partway and couldn't be put back. The journal
    /// still holds it.
    #[error(
        "stopped partway ({0}), and the files couldn't be put back yet; Overtone does that the next time it can"
    )]
    Unfinished(Box<FsError>),
    #[error("{path} is missing or damaged, so nothing was changed")]
    Damaged { path: PathBuf },
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl FsError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
