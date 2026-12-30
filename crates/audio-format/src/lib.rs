//! Container parsing and audio-only content hashing without DSP, ML, or
//! audio device dependencies.
//!
//! Kept separate from `overtone-audio` so lightweight crates (such as
//! `overtone-companion` in mirror mode) can hash audio payloads without
//! pulling in decoders, FFTs, ML models, or audio output drivers.

pub mod hash;

use std::path::PathBuf;

use thiserror::Error;

/// Errors produced while locating or hashing an audio file's container payload.
#[derive(Debug, Error)]
pub enum FormatError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("unsupported audio format: {0}")]
    UnsupportedFormat(String),
    /// The container was recognized but its structure is truncated or
    /// inconsistent.
    #[error("malformed {container} file at {path}: {reason}")]
    Malformed {
        path: PathBuf,
        container: &'static str,
        reason: String,
    },
}
