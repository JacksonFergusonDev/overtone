//! Starting the API and the scheduler, and stopping them cleanly.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use overtone_companion::{CompanionServerConfig, CompanionServerHandle, PairingPayload};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::config::{Prepared, ServerConfig, ServerError};
use crate::maintenance::run_pass;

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

    /// Asks for a scan and audit now instead of at the next interval.
    pub fn scan_now(&self) {
        self.scan_now.notify_one();
    }

    /// Stops the audit between tracks, stops the API, and waits for the
    /// scheduler to finish. A scan in progress is not interrupted: it saves in
    /// batches, so stopping the process mid-scan is safe too, just wasteful.
    pub async fn shutdown(self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.stop.notify_one();
        self.api.shutdown();
        let _ = self.scheduler.await;
    }
}

/// How long after the last file settles the next scan may run.
const SETTLE_SLACK: Duration = Duration::from_secs(5);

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
        let job = {
            let prepared = prepared.clone();
            let cancel = Arc::clone(&cancel);
            let (settle, threads) = (config.settle, config.audit_threads);
            tokio::task::spawn_blocking(move || run_pass(&prepared, settle, threads, &cancel))
        };
        let mut wait = config.scan_interval;
        match job.await {
            Ok(Ok(report)) => {
                // Files that were still copying are read as soon as they have
                // settled, not a whole interval later.
                if report.scan.deferred > 0 {
                    let soon = config.settle + SETTLE_SLACK;
                    wait = if wait.is_zero() { soon } else { wait.min(soon) };
                }
            }
            Ok(Err(err)) => log::error!("scheduled scan failed: {err}"),
            Err(err) => log::error!("scheduled scan stopped unexpectedly: {err}"),
        }
        tokio::select! {
            () = stop.notified() => return,
            () = scan_now.notified() => log::info!("scan requested"),
            () = sleep_or_forever(wait) => {}
        }
    }
}

async fn sleep_or_forever(wait: Duration) {
    if wait.is_zero() {
        std::future::pending::<()>().await;
    } else {
        tokio::time::sleep(wait).await;
    }
}
