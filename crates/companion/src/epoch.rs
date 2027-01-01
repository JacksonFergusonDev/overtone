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
//!
//! The marker cannot see a restore that brings the marker back with the
//! database (a snapshot of the whole state folder). Clients cover that: each request names the epoch and
//! revision the client last saw, and a client that saw a higher revision than
//! the host has now, in the host's current epoch, proves the database went
//! back. See [`check_client`].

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

/// Serializes writes of the marker file: requests run side by side, and
/// without this one could write its lower revision over another's higher one.
static WRITING: Mutex<()> = Mutex::new(());

/// Replaces the marker in one step, so a crash never leaves half of one.
fn write(path: &Path, epoch: &str, highest_rev: u64) -> Result<(), CompanionError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let io = |source| CompanionError::Io {
        path: path.to_path_buf(),
        source,
    };
    let mut temp = tempfile::Builder::new()
        .prefix(".catalog-epoch-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(io)?;
    std::io::Write::write_all(
        temp.as_file_mut(),
        format!("{epoch}\n{highest_rev}\n").as_bytes(),
    )
    .map_err(io)?;
    temp.as_file().sync_all().map_err(io)?;
    temp.persist(path).map_err(|err| io(err.error))?;
    Ok(())
}

/// Checks the database against the marker at `path` when the host starts, and
/// starts a new epoch if the database is not the one the clients know. Returns
/// the epoch in force, and whether it is a new one.
pub fn check_on_start(lib: &Library, path: &Path) -> Result<(String, bool), CompanionError> {
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let current = read(path);
    let server = lib.companion_server();
    let epoch = server.companion_catalog_epoch()?;
    let rev = server.companion_server_rev()?;
    let went_back = current
        .as_ref()
        .is_some_and(|m| m.epoch != epoch || rev < m.highest_rev);
    let epoch = if went_back {
        server.skip_reused_ids()?;
        server.rotate_companion_catalog_epoch()?
    } else {
        epoch
    };
    let highest = current
        .filter(|_| !went_back)
        .map_or(rev, |m| m.highest_rev.max(rev));
    write(path, &epoch, highest)?;
    Ok((epoch, went_back))
}

/// Records that a client was told revision `rev` of `epoch`. Best effort: a
/// failure to write only weakens the check at the next start.
///
/// A different epoch is ignored. The marker is written with a new epoch when
/// one starts (at start, or by [`check_client`]), so a request that is still
/// serving the epoch before a rotation must not put the old one back: the next
/// start would take that for a restore and rotate again.
pub fn record_served(path: &Path, epoch: &str, rev: u64) {
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let current = read(path);
    if current
        .as_ref()
        .is_none_or(|m| m.epoch == epoch && m.highest_rev < rev)
    {
        let _ = write(path, epoch, rev);
    }
}

/// What a client says it last saw: the catalog epoch, and the revision of it
/// that it stored.
#[derive(Debug, Clone, Copy)]
pub struct Seen<'a> {
    pub epoch: &'a str,
    pub rev: u64,
}

/// Checks what a client last saw against the database, and starts a new epoch
/// if that proves the database went back. Returns the epoch in force after the
/// check, which the caller compares with the client's own: a client with a
/// different one holds IDs from before.
///
/// A client in this host's current epoch that saw a revision above the
/// current one is the proof. Revisions only grow within an epoch, so the host
/// once reached that number and has since lost it: a backup was restored, with
/// or without its marker file, or the desktop app's own library was. The
/// client of another epoch proves nothing: it saw a database that was
/// replaced before, and the epoch changed then.
///
/// This is the second layer. A restore made while the server is stopped is
/// noticed at start by [`check_on_start`] when the marker disagrees with the
/// database. This catches the rest, but only once a client that had seen later
/// data asks. Until then the host hands out IDs the restore took back.
///
/// The comparison, the skip in IDs, and the new epoch happen in one write
/// transaction, so two requests that both detect it cause one rotation: the
/// second finds a new epoch and no longer matches.
pub fn check_client(
    lib: &Library,
    marker: Option<&Path>,
    seen: Option<Seen<'_>>,
) -> Result<String, CompanionError> {
    let epoch = lib.companion_server().companion_catalog_epoch()?;
    let Some(seen) = seen else {
        return Ok(epoch);
    };
    // Almost every request is an ordinary client. Looking first keeps them
    // from taking the write lock. Revisions only grow, so a client that is not
    // ahead now will not be later, and one that looks ahead is checked again
    // under the lock.
    if seen.epoch != epoch || seen.rev <= lib.companion_server().companion_server_rev()? {
        return Ok(epoch);
    }
    let (epoch, rotated_at) = lib.transaction(|lib| {
        let server = lib.companion_server();
        let epoch = server.companion_catalog_epoch()?;
        let rev = server.companion_server_rev()?;
        if seen.epoch != epoch || seen.rev <= rev {
            return Ok::<_, CompanionError>((epoch, None));
        }
        server.skip_reused_ids()?;
        Ok((server.rotate_companion_catalog_epoch()?, Some(rev)))
    })?;
    if let (Some(marker), Some(rev)) = (marker, rotated_at) {
        let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        // The revisions clients were told belong to the epoch before.
        write(marker, &epoch, rev)?;
    }
    Ok(epoch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_on_start_writes_atomically_without_fixed_tmp_and_detects_rollback() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let marker = dir.path().join("library.sqlite.catalog-epoch");
        let lib = Library::open_in_memory().expect("open");

        let (epoch1, rotated1) = check_on_start(&lib, &marker).expect("first start");
        assert!(!rotated1);
        assert_eq!(
            read(&marker),
            Some(Marker {
                epoch: epoch1.clone(),
                highest_rev: lib.companion_server().companion_server_rev().expect("rev"),
            })
        );

        // Concurrent `record_served` + `check_on_start` leave no leftover temp files.
        std::thread::scope(|scope| {
            for rev in 1..=8 {
                let marker = &marker;
                let epoch = &epoch1;
                scope.spawn(move || record_served(marker, epoch, rev));
            }
        });
        assert_eq!(
            read(&marker),
            Some(Marker {
                epoch: epoch1.clone(),
                highest_rev: 8,
            })
        );
        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .expect("readdir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(entries.len(), 1, "no leftover temp files: {entries:?}");

        // Database revision is behind marker (8), so `check_on_start` rotates.
        let (epoch2, rotated2) = check_on_start(&lib, &marker).expect("rollback start");
        assert!(rotated2);
        assert_ne!(epoch2, epoch1);
        assert_eq!(
            read(&marker),
            Some(Marker {
                epoch: epoch2,
                highest_rev: lib.companion_server().companion_server_rev().expect("rev"),
            })
        );
    }
}
