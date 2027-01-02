//! Serato DJ `.crate` reader, writer, and sync planner.
//!
//! See `engineering/decisions/dj-software-sync.md` for why Overtone uses a
//! custom zero-dependency TLV codec rather than `triseratops` (whose library
//! module is read-only) and avoids writing `database V2`.
//!
//! The pieces, one module each:
//!
//! - [`codec`] parses and serializes `.crate` files losslessly.
//! - [`paths`] maps absolute paths to `_Serato_` folders and `ptrk` strings.
//! - [`names`] builds and parses `A%%B.crate` file names.
//! - [`neworder`] reads and edits `neworder.pref`.
//! - [`plan`] makes a dry-run [`SeratoSyncPlan`] for the crates Overtone owns.
//! - [`reorder`] finds block crates reordered in Serato, which a plan leaves alone.
//! - [`apply`] turns a plan into a journaled write.
//! - [`restore`] plans putting a backup back.
//! - [`smart`] reads smart crates (`.scrate`), never writes them.
//! - [`running`] detects a running Serato DJ.
//! - [`history`] reads Serato's play history, read-only.
//! - [`library`] reads key and BPM from Serato's own library, read-only.
//! - [`tags`] reads cues, loops, and beatgrids from audio files, read-only.

use thiserror::Error;

pub mod apply;
pub mod codec;
pub mod history;
pub mod library;
pub mod names;
pub mod neworder;
pub mod paths;
pub mod plan;
pub mod reorder;
pub mod restore;
pub mod running;
pub mod smart;
pub mod tags;
#[cfg(test)]
mod testutil;

pub use apply::{ApplyReport, WRITE_KIND, write_set};
pub use codec::{
    CRATE_VERSION, Column, Content, CrateFile, DEFAULT_COLUMNS, Record, SortOrder, Tag,
};
pub use names::{
    SUBCRATE_SEPARATOR, crate_filename, crate_name, name_key, parse_crate_filename,
    parse_crate_name, sanitize_segment,
};
pub use neworder::NewOrder;
pub use paths::{SERATO_DIR_NAME, absolute_path_for, path_key, same_path, serato_dir_for};
pub use plan::{
    DEFAULT_ROOT_CRATE, DesiredCrate, FileAction, NEWORDER_FILE, NewOrderChange, SeratoFilePlan,
    SeratoSyncPlan, SkippedTrack, plan_sync, plan_sync_blocks,
};
pub use reorder::{BlockCrate, KeepOvertone, SeratoReorder, WrittenCrate};
pub use restore::{
    CrateBackup, CrateChange, RestoredCrate, SeratoRestore, SeratoRestorePlan, plan_restore,
};
pub use running::serato_running;
pub use smart::{
    SMART_CRATE_EXTENSION, SMART_CRATES_DIR, SmartComparison, SmartCrate, SmartCrateSummary,
    SmartField, SmartRule, SmartValue, read_smart_crates,
};
pub use tags::{SeratoTags, read_serato_tags};

/// Errors produced when encoding, decoding, planning, or applying Serato
/// crate changes.
#[derive(Debug, Error)]
pub enum SeratoError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid Serato crate binary data: {0}")]
    InvalidFormat(String),
    #[error("{0}")]
    InvalidName(String),
    #[error(transparent)]
    Fs(#[from] overtone_fs::FsError),
    #[error("Serato DJ is running; close it before syncing so it doesn't overwrite the changes")]
    SeratoRunning,
    #[error("{0}")]
    StalePlan(String),
}
