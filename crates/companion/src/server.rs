//! Embedded `axum` HTTP server for the desktop companion host.

use std::io::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use axum::body::{Body, Bytes};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use flate2::Compression;
use flate2::write::GzEncoder;
use overtone_library::Library;
use overtone_model::{AudioFormat, TrackId};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, oneshot};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::CompanionError;
use crate::catalog::{apply_ops, export_catalog};
use crate::protocol::{
    AudioQuery, CATALOG_FORMATS, CatalogResponse, HealthResponse, IdentityResponse,
    MusicMapResponse, OpsBatchRequest, PROTOCOL_VERSION, PairRequest, PairResponse, PairingPayload,
};
use crate::token::{
    MAX_PAIRING_ATTEMPTS, generate_pairing_code, generate_token, hash_token, now_millis,
    pairing_expires_at,
};
use crate::transcode::{AudioSource, TranscodeCache, needs_transcode, resolve_audio_file};

/// Configuration for starting the desktop companion HTTP server.
#[derive(Debug, Clone)]
pub struct CompanionServerConfig {
    pub library_path: PathBuf,
    pub host_id: String,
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

/// The full catalog as of one revision, as JSON, and gzipped once someone asks.
/// Building it reads every track, so it is built once per revision and shared.
struct CachedCatalog {
    rev: u64,
    epoch: String,
    json: Bytes,
    gzip: OnceLock<Bytes>,
    /// The same catalog for apps from before [`CATALOG_FORMATS`], made when
    /// one asks.
    legacy: OnceLock<Arc<CachedCatalog>>,
}

impl CachedCatalog {
    /// Shares the cached bytes: a response costs no copy of the catalog.
    fn gzipped(&self) -> Bytes {
        self.gzip.get_or_init(|| gzip(&self.json)).clone()
    }

    /// The catalog with only the formats every version of the app can read.
    fn legacy(&self) -> Result<Arc<Self>, serde_json::Error> {
        if let Some(legacy) = self.legacy.get() {
            return Ok(Arc::clone(legacy));
        }
        let mut catalog: CatalogResponse = serde_json::from_slice(&self.json)?;
        for track in &mut catalog.tracks {
            if let Some(format @ (AudioFormat::Opus | AudioFormat::Vorbis)) =
                &mut track.properties.format
            {
                *format = AudioFormat::Other;
            }
        }
        let legacy = Arc::new(Self {
            rev: self.rev,
            epoch: self.epoch.clone(),
            json: serde_json::to_vec(&catalog)?.into(),
            gzip: OnceLock::new(),
            legacy: OnceLock::new(),
        });
        Ok(Arc::clone(self.legacy.get_or_init(|| legacy)))
    }
}

/// What a running server needs to start a pairing session, apart from the
/// server, so that it can be taken to a thread that may block.
pub struct Pairing {
    library_path: PathBuf,
    host_id: String,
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
    host_id: String,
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
    host_id: &str,
    host_name: &str,
    urls: Vec<String>,
) -> Result<PairingPayload, CompanionError> {
    let code = generate_pairing_code();
    let expires_at = pairing_expires_at();
    lib.start_companion_pairing(&code, expires_at)?;
    Ok(PairingPayload {
        protocol_version: PROTOCOL_VERSION,
        host_id: host_id.to_owned(),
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
    tokio::task::spawn_blocking(move || Library::open(&pairing_library)?.end_companion_pairing())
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

/// Detects the IPv4 addresses a phone can reach this computer at: the LAN
/// address first, then the Tailscale address when Tailscale is connected.
#[must_use]
pub fn reachable_urls(port: u16) -> Vec<String> {
    let lan = local_ipv4_toward(Ipv4Addr::new(1, 1, 1, 1));
    let tailscale = local_ipv4_toward(TAILSCALE_SERVICE_IP).filter(|ip| is_tailscale_address(*ip));
    let mut addresses: Vec<Ipv4Addr> = Vec::new();
    for ip in [lan, tailscale].into_iter().flatten() {
        if !addresses.contains(&ip) {
            addresses.push(ip);
        }
    }
    if addresses.is_empty() {
        addresses.push(Ipv4Addr::LOCALHOST);
    }
    addresses
        .into_iter()
        .map(|ip| format!("http://{ip}:{port}"))
        .collect()
}

/// Tailscale's own resolver address, routed only while Tailscale is connected.
const TAILSCALE_SERVICE_IP: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 100);

/// Whether `ip` is in `100.64.0.0/10`, the range Tailscale assigns from.
const fn is_tailscale_address(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && b & 0b1100_0000 == 64
}

/// The local address the OS would use to reach `target`. Connecting a UDP
/// socket only consults the routing table; no packet is sent.
fn local_ipv4_toward(target: Ipv4Addr) -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect((target, 80)).ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    raw.strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

fn authenticate_request(
    lib: &Library,
    headers: &HeaderMap,
) -> Result<String, (StatusCode, String)> {
    let token = extract_bearer_token(headers)
        .ok_or_else(|| (StatusCode::UNAUTHORIZED, "missing bearer token".to_string()))?;
    let hashed = hash_token(token);
    let device = lib
        .find_active_companion_device_by_token_hash(&hashed)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                "invalid or revoked token".to_string(),
            )
        })?;
    let _ = lib.touch_companion_device(&device.device_id);
    Ok(device.device_id)
}

async fn handle_pair(
    State(state): State<ServerState>,
    Json(req): Json<PairRequest>,
) -> Result<Json<PairResponse>, (StatusCode, String)> {
    let req_code = req.code.clone();
    if req
        .host_id
        .as_ref()
        .is_some_and(|id| *id != state.config.host_id)
    {
        return Err((
            StatusCode::CONFLICT,
            format!(
                "this is {}, not the desktop asked for",
                state.config.host_name
            ),
        ));
    }
    let device_name = req.device_name.trim().to_string();
    let device_name = if device_name.is_empty() {
        "Android Companion".to_string()
    } else {
        device_name
    };
    let device_id = Uuid::new_v4().to_string();
    let token = generate_token();
    let token_hash = hash_token(&token);
    let lib_path = state.config.library_path.clone();
    let previous_hash = req.previous_token.as_deref().map(hash_token);
    let device_id_clone = device_id.clone();

    let paired = tokio::task::spawn_blocking(move || -> Result<bool, String> {
        let lib = Library::open(&lib_path).map_err(|e| e.to_string())?;
        lib.transaction(|lib| {
            let matched =
                lib.redeem_companion_pairing(&req_code, now_millis(), MAX_PAIRING_ATTEMPTS)?;
            if !matched {
                // Return Ok(false) so the transaction commits the incremented
                // failed-attempt count (or deletion of an expired/exhausted code).
                return Ok::<_, overtone_library::LibraryError>(false);
            }
            let old = match previous_hash {
                Some(hash) => lib.find_active_companion_device_by_token_hash(&hash)?,
                None => None,
            };
            // A phone that pairs again keeps the name it was given first.
            let name = old.as_ref().map_or(&device_name, |device| &device.name);
            lib.insert_companion_device(&device_id_clone, name, &token_hash)?;
            if let Some(old) = old {
                lib.revoke_companion_device(&old.device_id)?;
            }
            Ok(true)
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

    if !paired {
        return Err((
            StatusCode::UNAUTHORIZED,
            "invalid or expired pairing code".to_string(),
        ));
    }

    Ok(Json(PairResponse {
        host_id: state.config.host_id.clone(),
        host_name: state.config.host_name.clone(),
        device_id,
        token,
    }))
}

async fn handle_identity(State(state): State<ServerState>) -> Json<IdentityResponse> {
    Json(IdentityResponse {
        host_id: state.config.host_id.clone(),
    })
}

async fn handle_health(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Result<Json<HealthResponse>, (StatusCode, String)> {
    let lib_path = state.config.library_path.clone();
    let host_id = state.config.host_id.clone();
    let host_name = state.config.host_name.clone();

    tokio::task::spawn_blocking(move || {
        let lib = Library::open(&lib_path)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let summary = lib
            .summary()
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let server_rev = lib
            .companion_server_rev()
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let transcode_available = overtone_ffmpeg::Ffmpeg::locate().is_ok();
        Ok(Json(HealthResponse {
            protocol_version: PROTOCOL_VERSION,
            host_id,
            host_name,
            server_rev,
            track_count: summary.track_count,
            transcode_available,
        }))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

#[derive(Debug, Deserialize)]
struct CatalogQuery {
    #[serde(default)]
    since_rev: u64,
    /// The catalog epoch `since_rev` belongs to, from a client that has one.
    epoch: Option<String>,
    /// See [`CATALOG_FORMATS`]. Missing from apps that predate it.
    formats: Option<String>,
}

async fn handle_catalog(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Query(query): Query<CatalogQuery>,
) -> Result<Response, (StatusCode, String)> {
    let lib_path = state.config.library_path.clone();
    let host_id = state.config.host_id.clone();
    let cache = Arc::clone(&state.catalog_cache);
    let builds = Arc::clone(&state.catalog_builds);
    let marker = state.config.epoch_marker.clone();
    let wants_gzip = accepts_gzip(&headers);

    tokio::task::spawn_blocking(move || {
        let internal =
            |e: &dyn std::fmt::Display| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        let lib = Library::open(&lib_path).map_err(|e| internal(&e))?;
        let _device_id = authenticate_request(&lib, &headers)?;
        // First, so that what follows is of the epoch in force after it: a
        // client that proves the database went back gets the new epoch with
        // the full catalog, never the old one.
        let seen = query
            .epoch
            .as_deref()
            .filter(|_| query.since_rev > 0)
            .map(|epoch| crate::epoch::Seen {
                epoch,
                rev: query.since_rev,
            });
        crate::epoch::check_client(&lib, marker.as_deref(), seen).map_err(|e| internal(&e))?;
        // A revision means something only in its own epoch.
        let same_epoch = |epoch: &str| query.epoch.as_deref().is_none_or(|sent| sent == epoch);
        let record_served = |epoch: &str, rev: u64| {
            if let Some(marker) = &marker {
                crate::epoch::record_served(marker, epoch, rev);
            }
        };

        // Nothing new: a small answer, not worth caching.
        let rev = lib.companion_server_rev().map_err(|e| internal(&e))?;
        let epoch = lib.companion_catalog_epoch().map_err(|e| internal(&e))?;
        if query.since_rev > 0 && query.since_rev == rev && same_epoch(&epoch) {
            let unchanged =
                export_catalog(&lib, &host_id, query.since_rev).map_err(|e| internal(&e))?;
            // The epoch could have changed since it was read above.
            if same_epoch(&unchanged.catalog_epoch) {
                record_served(&unchanged.catalog_epoch, unchanged.server_rev);
                let json = serde_json::to_vec(&unchanged).map_err(|e| internal(&e))?;
                return Ok(json_response(json.into(), false));
            }
        }

        // A new epoch can start between reading the epoch and building the
        // catalog, by another request that finds the database went back. A
        // build is read in one snapshot, so it is whole, but its epoch may be
        // the one before. Try again, which finds the new one.
        let mut attempts = 0;
        let cached = loop {
            attempts += 1;
            let rev = lib.companion_server_rev().map_err(|e| internal(&e))?;
            let epoch = lib.companion_catalog_epoch().map_err(|e| internal(&e))?;
            let cached = {
                // Held while building, so requests that arrive together share
                // one build instead of each reading the whole library.
                let mut slot = cache
                    .lock()
                    .map_err(|_| internal(&"catalog cache lock poisoned"))?;
                if let Some(hit) = slot.as_ref().filter(|c| c.rev == rev && c.epoch == epoch) {
                    Arc::clone(hit)
                } else {
                    let catalog = export_catalog(&lib, &host_id, 0).map_err(|e| internal(&e))?;
                    builds.fetch_add(1, Ordering::Relaxed);
                    let built = Arc::new(CachedCatalog {
                        rev: catalog.server_rev,
                        epoch: catalog.catalog_epoch.clone(),
                        json: serde_json::to_vec(&catalog)
                            .map_err(|e| internal(&e))?
                            .into(),
                        gzip: OnceLock::new(),
                        legacy: OnceLock::new(),
                    });
                    *slot = Some(Arc::clone(&built));
                    built
                }
            };
            let current = lib.companion_catalog_epoch().map_err(|e| internal(&e))?;
            // Three tries is far more than rotations in a row: each one needs
            // a client that saw more than the host has.
            if cached.epoch == current || attempts >= 3 {
                break cached;
            }
        };
        // The catalog can be newer than `rev`: a write may have landed since.
        record_served(&cached.epoch, cached.rev);
        let knows = |format: &str| {
            let formats = query.formats.as_deref().unwrap_or_default();
            formats.split(',').any(|known| known == format)
        };
        let cached = if CATALOG_FORMATS.split(',').all(knows) {
            cached
        } else {
            cached.legacy().map_err(|e| internal(&e))?
        };
        Ok(if wants_gzip {
            json_response(cached.gzipped(), true)
        } else {
            json_response(cached.json.clone(), false)
        })
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

fn json_response(body: Bytes, gzip: bool) -> Response {
    let mut response = Response::new(Body::from(body));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if gzip {
        headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    response
}

async fn handle_waveform(
    State(state): State<ServerState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<i64>,
) -> Result<Response, (StatusCode, String)> {
    let lib_path = state.config.library_path.clone();

    let data = tokio::task::spawn_blocking(move || {
        let lib = Library::open(&lib_path)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let stored = lib
            .waveform(TrackId(id))
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok::<Option<Vec<u8>>, (StatusCode, String)>(stored.map(|w| w.data))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;

    match data {
        Some(bytes) => Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/octet-stream")],
            bytes,
        )
            .into_response()),
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

/// The track's stored map, gzipped when the phone accepts it: a map holds
/// every beat and instrument curve, so it compresses well. 204 when the track
/// has no map, or only one from audio it no longer has.
async fn handle_music_map(
    State(state): State<ServerState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<i64>,
) -> Result<Response, (StatusCode, String)> {
    let lib_path = state.config.library_path.clone();
    let wants_gzip = accepts_gzip(&headers);

    let body = tokio::task::spawn_blocking(move || {
        let internal =
            |e: &dyn std::fmt::Display| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        let lib = Library::open(&lib_path).map_err(|e| internal(&e))?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let Some(stored) = lib.music_map(TrackId(id)).map_err(|e| internal(&e))? else {
            return Ok(None);
        };
        let current_audio = lib.track(TrackId(id)).map_err(|e| internal(&e))?.audio_hash;
        if stored.data.is_empty()
            || (stored.audio_hash.is_some() && stored.audio_hash != current_audio)
        {
            return Ok(None);
        }
        let Ok(map) = serde_json::from_slice(&stored.data) else {
            return Ok(None);
        };
        let response = MusicMapResponse {
            algorithm: stored.algorithm,
            version: stored.version,
            os_build: stored.os_build,
            audio_hash: stored.audio_hash,
            analyzed_at: stored.analyzed_at,
            summary: stored.summary,
            map,
        };
        let json = serde_json::to_vec(&response).map_err(|e| internal(&e))?;
        Ok::<Option<Vec<u8>>, (StatusCode, String)>(Some(json))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;

    let Some(json) = body else {
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    Ok(if wants_gzip {
        json_response(gzip(&json), true)
    } else {
        json_response(json.into(), false)
    })
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|part| part.trim().starts_with("gzip")))
}

fn gzip(bytes: &[u8]) -> Bytes {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    // Writing to a Vec cannot fail.
    let _ = encoder.write_all(bytes);
    encoder.finish().unwrap_or_default().into()
}

struct PreparedAudio {
    path: PathBuf,
    format: Option<AudioFormat>,
    sample_rate_hz: Option<u32>,
    audio_hash: Option<String>,
    track_id: i64,
    file_size: u64,
    modified_at: overtone_model::UnixMillis,
}

impl PreparedAudio {
    fn as_source(&self) -> AudioSource<'_> {
        AudioSource {
            path: &self.path,
            format: self.format,
            sample_rate_hz: self.sample_rate_hz,
            audio_hash: self.audio_hash.as_deref(),
            track_id: self.track_id,
            file_size: self.file_size,
            modified_at: self.modified_at,
        }
    }
}

enum AudioResolution {
    Ready(PathBuf, &'static str),
    NeedsTranscode(PreparedAudio),
}

fn map_audio_error(err: &CompanionError) -> (StatusCode, String) {
    let status = match err {
        CompanionError::SourceChanging(_) => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, err.to_string())
}

async fn handle_audio(
    State(state): State<ServerState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<i64>,
    Query(query): Query<AudioQuery>,
) -> Result<Response, (StatusCode, String)> {
    let lib_path = state.config.library_path.clone();
    let cache = TranscodeCache {
        dir: state.config.transcode_cache_dir.clone(),
        limit_bytes: state.config.transcode_cache_limit_bytes,
    };
    let range_header = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let if_range = headers.get(header::IF_RANGE).cloned();

    let cache_for_prepare = cache.clone();
    let resolution = tokio::task::spawn_blocking(move || {
        let lib = Library::open(&lib_path)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let track = lib
            .track(TrackId(id))
            .map_err(|_| (StatusCode::NOT_FOUND, format!("track {id} not found")))?;
        let source = PathBuf::from(&track.path);
        if !source.is_file() {
            return Err((
                StatusCode::NOT_FOUND,
                format!("audio file for track {id} is missing"),
            ));
        }
        let audio = AudioSource {
            path: &source,
            format: track.properties.format,
            sample_rate_hz: track.properties.sample_rate_hz,
            audio_hash: track.audio_hash.as_deref(),
            track_id: id,
            file_size: track.file_size,
            modified_at: track.modified_at,
        };
        // A transcode kept from the scanned audio is still that audio.
        let audio = if needs_transcode(&audio, query.quality, &cache_for_prepare) {
            audio.on_disk().map_err(|err| map_audio_error(&err))?
        } else {
            audio
        };
        if needs_transcode(&audio, query.quality, &cache_for_prepare) {
            Ok(AudioResolution::NeedsTranscode(PreparedAudio {
                path: audio.path.to_path_buf(),
                format: audio.format,
                sample_rate_hz: audio.sample_rate_hz,
                audio_hash: audio.audio_hash.map(ToOwned::to_owned),
                track_id: audio.track_id,
                file_size: audio.file_size,
                modified_at: audio.modified_at,
            }))
        } else {
            let (path, mime) = resolve_audio_file(&audio, query.quality, &cache_for_prepare)
                .map_err(|err| map_audio_error(&err))?;
            Ok(AudioResolution::Ready(path, mime))
        }
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;

    let (file_path, content_type) = match resolution {
        AudioResolution::Ready(path, mime) => (path, mime),
        AudioResolution::NeedsTranscode(prepared) => {
            // Acquire the transcode permit asynchronously before entering
            // `spawn_blocking`, so blocking pool threads are never pinned
            // waiting on permits. Closed means the server is stopping.
            let permit = Arc::clone(&state.transcode_permits)
                .acquire_owned()
                .await
                .map_err(|_| {
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "the server is stopping".to_owned(),
                    )
                })?;
            // Hold `permit` inside `spawn_blocking` while ffmpeg runs.
            // `resolve_audio_file` checks the cache again, so a request that
            // waited behind an encode of the same track reuses it.
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                resolve_audio_file(&prepared.as_source(), query.quality, &cache)
                    .map_err(|err| map_audio_error(&err))
            })
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??
        }
    };

    let mut file = tokio::fs::File::open(&file_path)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let meta = file
        .metadata()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let total_len = meta.len();
    let etag = file_etag(&meta);

    // The rest of a file that has changed since the start was sent does not
    // belong to that start, so then the whole file goes out.
    let range_applies = if_range.is_none() || if_range == etag;
    if let Some(range_raw) = range_header.filter(|_| range_applies)
        && let Some((start, end)) = parse_byte_range(&range_raw, total_len)
    {
        let chunk_len = end.saturating_sub(start).saturating_add(1);
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let mut resp = Response::new(stream_body(file, chunk_len));
        *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
        let h = resp.headers_mut();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        if let Ok(val) = HeaderValue::from_str(&format!("bytes {start}-{end}/{total_len}")) {
            h.insert(header::CONTENT_RANGE, val);
        }
        if let Ok(val) = HeaderValue::from_str(&chunk_len.to_string()) {
            h.insert(header::CONTENT_LENGTH, val);
        }
        if let Some(etag) = etag {
            h.insert(header::ETAG, etag);
        }
        return Ok(resp);
    }

    let mut resp = Response::new(stream_body(file, total_len));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(val) = HeaderValue::from_str(&total_len.to_string()) {
        h.insert(header::CONTENT_LENGTH, val);
    }
    if let Some(etag) = etag {
        h.insert(header::ETAG, etag);
    }
    Ok(resp)
}

/// Names this version of a file, from its size and modification time.
fn file_etag(meta: &std::fs::Metadata) -> Option<HeaderValue> {
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    HeaderValue::from_str(&format!("\"{:x}-{:x}\"", meta.len(), modified.as_nanos())).ok()
}

/// Streams `len` bytes from the file's current position, so a long WAV is never
/// held in memory whole.
fn stream_body(file: tokio::fs::File, len: u64) -> Body {
    Body::from_stream(ReaderStream::with_capacity(file.take(len), 64 * 1024))
}

fn parse_byte_range(raw: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = raw.strip_prefix("bytes=")?;
    let (start_s, end_s) = spec.split_once('-')?;
    let start: u64 = start_s.trim().parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.trim().is_empty() {
        total_len - 1
    } else {
        end_s.trim().parse::<u64>().ok()?.min(total_len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

async fn handle_ops(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<OpsBatchRequest>,
) -> Result<Json<crate::protocol::OpsBatchResponse>, (StatusCode, String)> {
    let lib_path = state.config.library_path.clone();
    let marker = state.config.epoch_marker.clone();

    tokio::task::spawn_blocking(move || {
        let mut lib = Library::open(&lib_path)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let device_id = authenticate_request(&lib, &headers)?;
        // A busy database fails the whole batch. The phone keeps its queue and
        // sends it again; ops that did land are recognized by their ID.
        let failed = |e: CompanionError| {
            let status = match &e {
                CompanionError::Library(err) if err.is_transient() => {
                    StatusCode::SERVICE_UNAVAILABLE
                }
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            (status, e.to_string())
        };
        // Before any op: a sender that saw more than this host has proves the
        // database went back, and the Vibe IDs in its ops are then not to be
        // trusted (`apply_ops` finds its Vibes by slug).
        let seen = match (&req.catalog_epoch, req.last_rev) {
            (Some(epoch), Some(rev)) if rev > 0 => Some(crate::epoch::Seen { epoch, rev }),
            _ => None,
        };
        crate::epoch::check_client(&lib, marker.as_deref(), seen).map_err(failed)?;
        let resp = apply_ops(&mut lib, &device_id, &req).map_err(failed)?;
        Ok(Json(resp))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_tailscale_addresses() {
        assert!(is_tailscale_address(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_tailscale_address(Ipv4Addr::new(100, 127, 255, 254)));
        assert!(!is_tailscale_address(Ipv4Addr::new(100, 128, 0, 1)));
        assert!(!is_tailscale_address(Ipv4Addr::new(192, 168, 1, 10)));
    }

    #[test]
    fn parses_byte_ranges() {
        assert_eq!(parse_byte_range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(parse_byte_range("bytes=2-4", 10), Some((2, 4)));
        assert_eq!(parse_byte_range("bytes=2-99", 10), Some((2, 9)));
        assert_eq!(parse_byte_range("bytes=10-", 10), None);
        assert_eq!(parse_byte_range("bytes=0-", 0), None);
    }
}
