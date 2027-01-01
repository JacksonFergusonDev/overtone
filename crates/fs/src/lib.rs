//! Guarded file writes shared by every Overtone crate that touches disk.
//!
//! Every write to a user file, DJ database, or crate file goes through this
//! crate so the safety rules in `AGENTS.md` are enforced in one place:
//! protected roots in development builds, timestamped backups, and atomic
//! replacement. Changes to DJ software data also go through a [`journal`], so
//! an interrupted one can be finished or undone. Shared fail-closed process
//! inspection lives behind the `process` feature for the DJ sync crates.

pub mod backup;
mod digest;
mod error;
pub mod faults;
pub mod journal;
pub mod paths;
#[cfg(feature = "process")]
pub mod process;
mod protect;
mod write;

pub use digest::Digest;
pub use error::FsError;
pub use protect::{PROTECTED_ROOTS_ENV, ProtectedRoots};
pub use write::{
    FileStamp, create_new_via_temp, edit_via_copy, move_to_backups, remove_guarded, rename_guarded,
    replace_guarded, timestamp_folder_name, utc_date, write_atomic, write_atomic_guarded,
};
