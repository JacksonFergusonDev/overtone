//! Telling when a host's database went back in time.
//!
//! Revision numbers only mean something within one history. If the database
//! is replaced by an older copy, such as a restored backup, its revisions
//! start again from an old number and later reach numbers that clients already
//! saw attached to different data. A client that asks "anything since 120?"
//! would then wrongly hear "no".
//!
//! A file beside the database remembers the epoch and the highest revision a
//! client was ever told. At start, a database whose epoch differs, or whose
//! revision is lower than that, is not the one the clients know: the host
//! starts a new epoch, and every client takes a full catalog once. It also
//! skips ahead in track and Vibe IDs, because the ones handed out since the
//! backup may still be in a client's queued edits.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use overtone_library::Library;

use crate::CompanionError;

/// What the marker file records.
#[derive(Debug, PartialEq, Eq)]
struct Marker {
    epoch: String,
    highest_rev: u64,
}

fn read(path: &Path) -> Option<Marker> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    Some(Marker {
        epoch: lines.next()?.trim().to_owned(),
        highest_rev: lines.next()?.trim().parse().ok()?,
    })
}

/// Replaces the marker in one step, so a crash never leaves half of one.
fn write(path: &Path, epoch: &str, highest_rev: u64) -> Result<(), CompanionError> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, format!("{epoch}\n{highest_rev}\n"))
        .and_then(|()| std::fs::rename(&temp, path))
        .map_err(|source| CompanionError::Io {
            path: path.to_path_buf(),
            source,
        })
}

/// Checks the database against the marker at `path` when the host starts, and
/// starts a new epoch if the database is not the one the clients know. Returns
/// the epoch in force, and whether it is a new one.
pub fn check_on_start(lib: &Library, path: &Path) -> Result<(String, bool), CompanionError> {
    let epoch = lib.companion_catalog_epoch()?;
    let rev = lib.companion_server_rev()?;
    let went_back = read(path).is_some_and(|m| m.epoch != epoch || rev < m.highest_rev);
    let epoch = if went_back {
        lib.skip_reused_ids()?;
        lib.rotate_companion_catalog_epoch()?
    } else {
        epoch
    };
    let highest = read(path)
        .filter(|_| !went_back)
        .map_or(rev, |m| m.highest_rev.max(rev));
    write(path, &epoch, highest)?;
    Ok((epoch, went_back))
}

/// Records that a client was told revision `rev`. Best effort: a failure to
/// write only weakens the check at the next start.
pub fn record_served(path: &Path, epoch: &str, rev: u64) {
    // Requests run side by side: without this, one could write its lower
    // revision over another's higher one.
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    if read(path).is_none_or(|m| m.epoch != epoch || m.highest_rev < rev) {
        let _ = write(path, epoch, rev);
    }
}
