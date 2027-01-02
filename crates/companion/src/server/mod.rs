//! Embedded `axum` HTTP server for the desktop companion host.

mod catalog_cache;
mod handlers;
mod net;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::routing::{get, post};
use overtone_library::Library;
use overtone_model::HostId;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, oneshot};

use crate::CompanionError;
use crate::protocol::{PROTOCOL_VERSION, PairingPayload};
use crate::token::{generate_pairing_code, pairing_expires_at};

use catalog_cache::CachedCatalog;
use handlers::{
    handle_audio, handle_catalog, handle_health, handle_identity, handle_music_map, handle_ops,
    handle_pair, handle_set_sheets, handle_waveform,
};
pub use net::reachable_urls;

/// Configuration for starting the desktop companion HTTP server.
#[derive(Debug, Clone)]
pub struct CompanionServerConfig {
    pub library_path: PathBuf,
    pub host_id: HostId,
    pub host_name: String,
    pub transcode_cache_dir: PathBuf,
    /// Size the transcode cache is trimmed to, such as
    /// [`crate::transcode::DEFAULT_CACHE_LIMIT_BYTES`].
    pub transcode_cache_limit_bytes: u64,
    pub bind_addr: SocketAddr,
    /// How many ffmpeg encodes may run at once. Further first-time requests
    /// for compact audio wait their turn; requests for original files or for
    /// transcodes already cached never wait. At least 1.
    pub max_concurrent_transcodes: usize,
    /// A file that remembers the highest catalog revision clients were told,
    /// kept beside the database (see [`crate::epoch`]). `None` skips it.
    pub epoch_marker: Option<PathBuf>,
}

#[derive(Clone)]
struct ServerState {
    config: Arc<CompanionServerConfig>,
    transcode_permits: Arc<Semaphore>,
    catalog_cache: Arc<Mutex<Option<Arc<CachedCatalog>>>>,
    catalog_builds: Arc<AtomicU64>,
}

/// What a running server needs to start a pairing session, apart from the
/// server, so that it can be taken to a thread that may block.
pub struct Pairing {
    library_path: PathBuf,
    host_id: HostId,
    host_name: String,
    port: u16,
}

impl Pairing {
    /// See [`CompanionServerHandle::create_pairing`].
    pub fn start(&self) -> Result<PairingPayload, CompanionError> {
        let lib = Library::open(&self.library_path)?;
        start_pairing(
            &lib,
            &self.host_id,
            &self.host_name,
            reachable_urls(self.port),
        )
    }
}

/// Handle to a running companion HTTP server. Dropping the handle does not
/// block; call [`Self::shutdown`] to stop the server cleanly.
pub struct CompanionServerHandle {
    addr: SocketAddr,
    host_id: HostId,
    host_name: String,
    library_path: PathBuf,
    catalog_builds: Arc<AtomicU64>,
    transcode_permits: Arc<Semaphore>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
}

impl CompanionServerHandle {
    pub const fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Generates a fresh 6-digit single-use pairing code valid for 5 minutes
    /// and returns the full [`PairingPayload`] for QR display and manual entry.
    /// The session is stored in the library database, so it also works when
    /// another process, such as `overtone-server pair`, starts it instead (see
    /// [`start_pairing`]).
    pub fn create_pairing(&self) -> Result<PairingPayload, CompanionError> {
        self.pairing().start()
    }

    /// [`Self::create_pairing`], to be started elsewhere.
    pub fn pairing(&self) -> Pairing {
        Pairing {
            library_path: self.library_path.clone(),
            host_id: self.host_id.clone(),
            host_name: self.host_name.clone(),
            port: self.addr.port(),
        }
    }

    /// How many times the full catalog has been built from the library since
    /// the server started. It is built once per revision, however many clients
    /// ask.
    #[must_use]
    pub fn catalog_builds(&self) -> u64 {
        self.catalog_builds.load(Ordering::Relaxed)
    }

    /// Signals the background server task to shut down gracefully. Requests
    /// waiting for their turn to transcode are turned away, so only encodes
    /// that already started hold up the process's exit.
    pub fn shutdown(&self) {
        self.transcode_permits.close();
        if let Ok(mut guard) = self.shutdown_tx.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(());
        }
    }
}

/// Starts a pairing session in `lib` and returns what a phone needs to use it:
/// a fresh 6-digit code that lives 5 minutes, works once, and is withdrawn
/// after 5 wrong guesses. `urls` are the addresses the phone should try, in
/// order. The running server reads the session from the same database.
pub fn start_pairing(
    lib: &Library,
    host_id: &HostId,
    host_name: &str,
    urls: Vec<String>,
) -> Result<PairingPayload, CompanionError> {
    let code = generate_pairing_code();
    let expires_at = pairing_expires_at();
    lib.companion_server()
        .start_companion_pairing(&code, expires_at)?;
    Ok(PairingPayload {
        protocol_version: PROTOCOL_VERSION,
        host_id: host_id.clone(),
        host_name: host_name.to_owned(),
        urls,
        code,
        expires_at,
    })
}

/// Starts the companion HTTP server on the current Tokio runtime.
pub async fn start_server(
    config: CompanionServerConfig,
) -> Result<CompanionServerHandle, CompanionError> {
    let listener = TcpListener::bind(config.bind_addr)
        .await
        .map_err(|err| CompanionError::Server(format!("bind {}: {err}", config.bind_addr)))?;
    let addr = listener
        .local_addr()
        .map_err(|err| CompanionError::Server(format!("local_addr: {err}")))?;

    let library_path = config.library_path.clone();
    let catalog_builds = Arc::new(AtomicU64::new(0));
    // A code shown before the host stopped must not work once it is back. Only
    // after binding: a second host that can't start leaves the first one's code.
    let pairing_library = library_path.clone();
    tokio::task::spawn_blocking(move || {
        Library::open(&pairing_library)?
            .companion_server()
            .end_companion_pairing()
    })
    .await
    .map_err(|err| CompanionError::Server(err.to_string()))??;
    let host_id = config.host_id.clone();
    let host_name = config.host_name.clone();
    let transcode_permits = Arc::new(Semaphore::new(config.max_concurrent_transcodes.max(1)));
    let state = ServerState {
        config: Arc::new(config),
        catalog_cache: Arc::new(Mutex::new(None)),
        catalog_builds: Arc::clone(&catalog_builds),
        transcode_permits: Arc::clone(&transcode_permits),
    };

    let app = Router::new()
        .route("/v1/identity", get(handle_identity))
        .route("/v1/health", get(handle_health))
        .route("/v1/pair", post(handle_pair))
        .route("/v1/catalog", get(handle_catalog))
        .route("/v1/tracks/{id}/waveform", get(handle_waveform))
        .route("/v1/tracks/{id}/music-map", get(handle_music_map))
        .route("/v1/tracks/{id}/audio", get(handle_audio))
        .route("/v1/set-sheets", get(handle_set_sheets))
        .route("/v1/ops", post(handle_ops))
        .with_state(state);

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    Ok(CompanionServerHandle {
        addr,
        host_id,
        host_name,
        library_path,
        catalog_builds,
        transcode_permits,
        shutdown_tx: Mutex::new(Some(shutdown_tx)),
    })
}
