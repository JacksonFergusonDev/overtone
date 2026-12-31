//! The scheduled job: scan the music folders, then audit what is new.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use overtone_core::audit::{AuditOptions, AuditReport, audit_tracks_with, pending_ids};
use overtone_core::model::TrackId;
use overtone_core::scan::{ScanOptions, ScanReport, scan_roots_with};
use overtone_library::Library;

use crate::config::{Prepared, ServerError};

/// Files with problems named in the log per pass. A folder the server may not
/// read would otherwise fill it every few minutes.
const FAILURES_LOGGED: usize = 20;

/// What one pass did.
#[derive(Debug)]
pub struct PassReport {
    pub scan: ScanReport,
    /// `None` when the pass was cancelled before the audit started.
    pub audit: Option<AuditReport>,
}

/// Scans every music folder, then audits the tracks that have no current
/// report: [`scan_pass`] and [`audit_pass`] with one `cancel`.
pub fn run_pass(
    prepared: &Prepared,
    settle: Duration,
    audit_threads: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<PassReport, ServerError> {
    let scan = scan_pass(prepared, settle, cancel)?;
    let audit = if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        None
    } else {
        audit_pass(prepared, audit_threads, cancel)?
    };
    Ok(PassReport { scan, audit })
}

/// Stops indexing the folders that an earlier run had in its settings and this
/// one does not, and flags their tracks missing. Their records stay, with their
/// Vibes and reviews, and a scan clears the flag if the folder comes back.
///
/// Only for a server starting up: a single `scan` of one folder says nothing
/// about the others.
pub fn drop_unconfigured_roots(prepared: &Prepared) -> Result<(), ServerError> {
    let library = Library::open(&prepared.library_path)?;
    for root in library.roots()? {
        if prepared
            .music_roots
            .iter()
            .any(|configured| configured.as_path() == Path::new(&root.path))
        {
            continue;
        }
        let gone: Vec<TrackId> = library
            .file_states_under(&root.path)?
            .into_iter()
            .filter(|state| state.missing_since.is_none())
            .filter(|state| {
                !prepared
                    .music_roots
                    .iter()
                    .any(|configured| Path::new(&state.path).starts_with(configured))
            })
            .map(|state| state.id)
            .collect();
        library.set_missing(&gone, Some(overtone_companion::token::now_millis()))?;
        library.remove_root(root.id)?;
        log::warn!(
            "{} is no longer one of the music folders: {} of its tracks are now flagged missing \
             (they keep their Vibes, and come back if you add the folder again)",
            root.path,
            gone.len()
        );
    }
    Ok(())
}

/// Scans the music folders in `prepared`. `cancel` stops it between files:
/// what was read is saved, and the next scan picks up the rest.
///
/// Opens its own database connection, so it can run beside the HTTP server.
/// Audio files are only read.
pub fn scan_pass(
    prepared: &Prepared,
    settle: Duration,
    cancel: &Arc<AtomicBool>,
) -> Result<ScanReport, ServerError> {
    let mut library = Library::open(&prepared.library_path)?;
    let scan = scan_roots_with(
        &mut library,
        &prepared.music_roots,
        &ScanOptions {
            min_age: settle,
            empty_root_is_unavailable: true,
            skip_unreadable: true,
            cancel: Some(Arc::clone(cancel)),
            ..ScanOptions::default()
        },
        &|_| {},
    )?;
    log::info!(
        "scan: {} added, {} updated, {} unchanged, {} missing, {} waiting to settle, {} problems in {} ms{}",
        scan.added,
        scan.updated,
        scan.unchanged,
        scan.missing,
        scan.deferred,
        scan.failed.len(),
        scan.elapsed_ms,
        if scan.cancelled {
            " (stopped early)"
        } else {
            ""
        }
    );
    for failure in scan.failed.iter().take(FAILURES_LOGGED) {
        log::warn!("scan: {}: {}", failure.path, failure.reason);
    }
    if scan.failed.len() > FAILURES_LOGGED {
        log::warn!(
            "scan: and {} more files with problems (can this user read the music folder?)",
            scan.failed.len() - FAILURES_LOGGED
        );
    }
    for root in &scan.unavailable_roots {
        log::warn!(
            "scan: music folder {root} is not reachable or is empty (is its disk mounted?); \
             its tracks were left alone"
        );
    }

    Ok(scan)
}

/// Audits the tracks that have no current report, or returns `None` if there
/// are none. `cancel` stops it between tracks: tracks being analyzed finish and
/// are saved, and the next audit does the rest. Run it after a scan, not
/// beside one, so its writes do not hold up the scan's.
pub fn audit_pass(
    prepared: &Prepared,
    audit_threads: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<Option<AuditReport>, ServerError> {
    let mut library = Library::open(&prepared.library_path)?;
    let ids = pending_ids(&library)?;
    if ids.is_empty() {
        return Ok(None);
    }
    log::info!("audit: {} tracks to analyze", ids.len());
    let audit = audit_tracks_with(
        &mut library,
        &ids,
        AuditOptions {
            threads: audit_threads,
            cancel: Some(Arc::clone(cancel)),
            skip_unreadable: true,
        },
        &|_| {},
    )?;
    log::info!(
        "audit: {} analyzed, {} skipped{}, {} flagged for review in {} ms",
        audit.analyzed,
        audit.skipped,
        if audit.cancelled {
            " (stopped early)"
        } else {
            ""
        },
        audit.flagged.len(),
        audit.elapsed_ms
    );
    if audit.skipped > 0 && !audit.cancelled {
        log::warn!(
            "audit: {} files could not be opened and will be tried again at the next pass",
            audit.skipped
        );
    }
    if !audit.ffmpeg_available {
        log::warn!(
            "audit: ffmpeg {} or newer is unavailable, so files Symphonia cannot decode are skipped",
            overtone_core::ffmpeg::MIN_MAJOR_VERSION
        );
    }
    Ok(Some(audit))
}
