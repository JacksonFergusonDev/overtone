//! The scheduled job: scan the music folders, then audit what is new.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use overtone_core::audit::{AuditOptions, AuditReport, audit_tracks_with, pending_ids};
use overtone_core::scan::{ScanOptions, ScanReport, scan_library_with};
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
/// report. The two never overlap, so the audit's writes do not hold up the
/// scan's. `cancel` stops the scan and the audit between files; files already
/// being read finish and are saved, and the next pass picks up the rest.
///
/// Opens its own database connection, so it can run beside the HTTP server.
/// Audio files are only read.
pub fn run_pass(
    prepared: &Prepared,
    settle: Duration,
    audit_threads: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<PassReport, ServerError> {
    let mut library = Library::open(&prepared.library_path)?;
    let scan = scan_library_with(
        &mut library,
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

    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(PassReport { scan, audit: None });
    }
    let ids = pending_ids(&library)?;
    if ids.is_empty() {
        return Ok(PassReport { scan, audit: None });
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
        log::warn!("audit: ffmpeg was not found, so files Symphonia cannot decode are skipped");
    }
    Ok(PassReport {
        scan,
        audit: Some(audit),
    })
}
