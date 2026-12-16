//! Starting the API and the scheduler, and stopping them cleanly.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use overtone_companion::{CompanionServerConfig, CompanionServerHandle, PairingPayload};
use overtone_core::audit::AuditReport;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::config::{Prepared, ServerConfig, ServerError};
use crate::maintenance::{audit_pass, drop_unconfigured_roots, scan_pass};

/// A server that is running: the companion API plus the scan and audit
/// scheduler.
pub struct RunningServer {
    api: CompanionServerHandle,
    prepared: Prepared,
    cancel: Arc<AtomicBool>,
    scan_now: Arc<Notify>,
    stop: Arc<Notify>,
    scheduler: JoinHandle<()>,
}

impl RunningServer {
    /// Checks `config`, opens the library, starts listening, and begins the
    /// first scan in the background. The API is up while that scan runs.
    pub async fn start(config: ServerConfig) -> Result<Self, ServerError> {
        let prepared = config.prepare()?;
        drop_unconfigured_roots(&prepared)?;
        let api = overtone_companion::start_server(CompanionServerConfig {
            library_path: prepared.library_path.clone(),
            host_id: prepared.host_id.clone(),
            host_name: config.host_name.clone(),
            transcode_cache_dir: prepared.transcode_dir.clone(),
            transcode_cache_limit_bytes: config.transcode_cache_limit_bytes,
            bind_addr: config.bind,
            max_concurrent_transcodes: config.max_concurrent_transcodes,
            epoch_marker: Some(prepared.epoch_marker.clone()),
        })
        .await?;
        crate::pairing::record_bind(&prepared.library_path, api.addr())?;
        log::info!(
            "serving the companion API for \"{}\" on http://{}",
            config.host_name,
            api.addr()
        );
        if !api.addr().ip().is_loopback() {
            log::warn!(
                "listening on {}, which is not loopback: the pairing code, the access token and \
                 your music cross the network without encryption unless something in front of \
                 the server adds it (see the user guide, tailscale serve)",
                api.addr().ip()
            );
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let scan_now = Arc::new(Notify::new());
        let stop = Arc::new(Notify::new());
        let scheduler = tokio::spawn(schedule(
            prepared.clone(),
            config,
            Arc::clone(&cancel),
            Arc::clone(&scan_now),
            Arc::clone(&stop),
        ));
        Ok(Self {
            api,
            prepared,
            cancel,
            scan_now,
            stop,
            scheduler,
        })
    }

    /// The address the API is listening on.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.api.addr()
    }

    /// The checked settings the server is running with.
    #[must_use]
    pub const fn prepared(&self) -> &Prepared {
        &self.prepared
    }

    /// Starts a 5 minute pairing session in this process.
    pub fn create_pairing(&self) -> Result<PairingPayload, overtone_companion::CompanionError> {
        self.api.create_pairing()
    }

    /// Asks for a scan now instead of at the next interval. An audit that is
    /// running pauses for it.
    pub fn scan_now(&self) {
        self.scan_now.notify_one();
    }

    /// Stops the scan or audit between files, stops the API, and waits for the
    /// scheduler to finish. What was read so far is saved.
    pub async fn shutdown(self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.stop.notify_one();
        self.api.shutdown();
        let _ = self.scheduler.await;
    }
}

/// How long after the last file settles the next scan may run.
const SETTLE_SLACK: Duration = Duration::from_secs(5);

/// Scans, then audits, then waits for the next scan. An audit of a new library
/// can take hours, so a scan that is due or asked for meanwhile pauses it
/// between tracks, and it goes on after that scan.
async fn schedule(
    prepared: Prepared,
    config: ServerConfig,
    cancel: Arc<AtomicBool>,
    scan_now: Arc<Notify>,
    stop: Arc<Notify>,
) {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let scan = {
            let (prepared, cancel, settle) = (prepared.clone(), Arc::clone(&cancel), config.settle);
            tokio::task::spawn_blocking(move || scan_pass(&prepared, settle, &cancel))
        };
        let mut wait = config.scan_interval;
        let mut scanned = false;
        match scan.await {
            Ok(Ok(report)) => {
                scanned = true;
                // Files that were still copying are read as soon as they have
                // settled, not a whole interval later.
                if report.deferred > 0 {
                    let soon = config.settle + SETTLE_SLACK;
                    wait = if wait.is_zero() { soon } else { wait.min(soon) };
                }
            }
            Ok(Err(err)) => log::error!("scheduled scan failed: {err}"),
            Err(err) => log::error!("scheduled scan stopped unexpectedly: {err}"),
        }
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        // Counted from the end of the scan, so a scan that takes longer than
        // the interval still leaves the audit time to get somewhere.
        let next_scan = sleep_or_forever(wait);
        tokio::pin!(next_scan);

        if scanned {
            let pause = Arc::new(AtomicBool::new(false));
            let mut audit = {
                let (prepared, pause, threads) =
                    (prepared.clone(), Arc::clone(&pause), config.audit_threads);
                tokio::task::spawn_blocking(move || audit_pass(&prepared, threads, &pause))
            };
            let stopping = tokio::select! {
                result = &mut audit => {
                    log_audit_failure(result);
                    None
                }
                () = stop.notified() => Some(true),
                () = scan_now.notified() => Some(false),
                () = &mut next_scan => Some(false),
            };
            if let Some(stopping) = stopping {
                pause.store(true, Ordering::Relaxed);
                log_audit_failure(audit.await);
                if stopping {
                    return;
                }
                log::info!("audit paused for a scan");
                continue;
            }
        }
        tokio::select! {
            () = stop.notified() => return,
            () = scan_now.notified() => log::info!("scan requested"),
            () = &mut next_scan => {}
        }
    }
}

fn log_audit_failure(
    result: Result<Result<Option<AuditReport>, ServerError>, tokio::task::JoinError>,
) {
    match result {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => log::error!("scheduled audit failed: {err}"),
        Err(err) => log::error!("scheduled audit stopped unexpectedly: {err}"),
    }
}

async fn sleep_or_forever(wait: Duration) {
    if wait.is_zero() {
        std::future::pending::<()>().await;
    } else {
        tokio::time::sleep(wait).await;
    }
}
