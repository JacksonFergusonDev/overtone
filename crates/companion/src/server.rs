//! Embedded `axum` HTTP server for the desktop companion host.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use overtone_library::Library;
use overtone_model::TrackId;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::CompanionError;
use crate::catalog::{apply_ops, export_catalog};
use crate::protocol::{
    AudioQuery, HealthResponse, OpsBatchRequest, PROTOCOL_VERSION, PairRequest, PairResponse,
    PairingPayload,
};
use crate::token::{ActivePairing, generate_token, hash_token};
use crate::transcode::resolve_audio_file;

/// Configuration for starting the desktop companion HTTP server.
#[derive(Debug, Clone)]
pub struct CompanionServerConfig {
    pub library_path: PathBuf,
    pub host_id: String,
    pub host_name: String,
    pub transcode_cache_dir: PathBuf,
    pub bind_addr: SocketAddr,
}

#[derive(Clone)]
struct ServerState {
    config: Arc<CompanionServerConfig>,
    pairing: Arc<Mutex<Option<ActivePairing>>>,
}

/// Handle to a running companion HTTP server. Dropping the handle does not
/// block; call [`Self::shutdown`] to stop the server cleanly.
pub struct CompanionServerHandle {
    addr: SocketAddr,
    host_id: String,
    host_name: String,
    pairing: Arc<Mutex<Option<ActivePairing>>>,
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
    pub fn create_pairing(&self) -> PairingPayload {
        let session = ActivePairing::new();
        let code = session.code.clone();
        let expires_at = session.expires_at;
        if let Ok(mut guard) = self.pairing.lock() {
            *guard = Some(session);
        }
        PairingPayload {
            protocol_version: PROTOCOL_VERSION,
            host_id: self.host_id.clone(),
            host_name: self.host_name.clone(),
            urls: reachable_urls(self.addr.port()),
            code,
            expires_at,
        }
    }

    /// Signals the background server task to shut down gracefully.
    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.shutdown_tx.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(());
        }
    }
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

    let pairing = Arc::new(Mutex::new(None));
    let host_id = config.host_id.clone();
    let host_name = config.host_name.clone();
    let state = ServerState {
        config: Arc::new(config),
        pairing: Arc::clone(&pairing),
    };

    let app = Router::new()
        .route("/v1/health", get(handle_health))
        .route("/v1/pair", post(handle_pair))
        .route("/v1/catalog", get(handle_catalog))
        .route("/v1/tracks/{id}/waveform", get(handle_waveform))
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
        pairing,
        shutdown_tx: Mutex::new(Some(shutdown_tx)),
    })
}

/// Detects reachable LAN IPv4 addresses for pairing URLs.
#[must_use]
pub fn reachable_urls(port: u16) -> Vec<String> {
    let mut urls = Vec::new();
    // UDP connect trick: asks the OS routing table for our primary outbound LAN
    // IPv4 without sending any packets.
    if let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        && sock.connect((Ipv4Addr::new(1, 1, 1, 1), 80)).is_ok()
        && let Ok(local) = sock.local_addr()
        && let IpAddr::V4(v4) = local.ip()
        && !v4.is_loopback()
    {
        urls.push(format!("http://{v4}:{port}"));
    }
    if urls.is_empty() {
        urls.push(format!("http://127.0.0.1:{port}"));
    }
    urls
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
    let matched = {
        let mut guard = state.pairing.lock().map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock poisoned".to_string(),
            )
        })?;
        if guard.as_ref().is_some_and(|p| p.matches(&req.code)) {
            *guard = None;
            true
        } else {
            false
        }
    };

    if !matched {
        return Err((
            StatusCode::UNAUTHORIZED,
            "invalid or expired pairing code".to_string(),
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

    let device_id_clone = device_id.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let lib = Library::open(&lib_path).map_err(|e| e.to_string())?;
        lib.insert_companion_device(&device_id_clone, &device_name, &token_hash)
            .map_err(|e| e.to_string())?;
        Ok(())
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(Json(PairResponse {
        host_id: state.config.host_id.clone(),
        host_name: state.config.host_name.clone(),
        device_id,
        token,
    }))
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
}

async fn handle_catalog(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Query(query): Query<CatalogQuery>,
) -> Result<Json<crate::protocol::CatalogResponse>, (StatusCode, String)> {
    let lib_path = state.config.library_path.clone();
    let host_id = state.config.host_id.clone();

    tokio::task::spawn_blocking(move || {
        let lib = Library::open(&lib_path)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let catalog = export_catalog(&lib, &host_id, query.since_rev)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(catalog))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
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

async fn handle_audio(
    State(state): State<ServerState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<i64>,
    Query(query): Query<AudioQuery>,
) -> Result<Response, (StatusCode, String)> {
    let lib_path = state.config.library_path.clone();
    let cache_dir = state.config.transcode_cache_dir.clone();
    let range_header = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let (file_path, content_type) = tokio::task::spawn_blocking(move || {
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
        resolve_audio_file(
            &source,
            track.properties.format,
            track.audio_hash.as_deref(),
            id,
            query.quality,
            &cache_dir,
        )
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;

    let mut file = tokio::fs::File::open(&file_path)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let meta = file
        .metadata()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let total_len = meta.len();

    if let Some(range_raw) = range_header
        && let Some((start, end)) = parse_byte_range(&range_raw, total_len)
    {
        let chunk_len = end.saturating_sub(start).saturating_add(1);
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let mut buf = vec![0u8; usize::try_from(chunk_len).unwrap_or(0)];
        file.read_exact(&mut buf)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let mut resp = Response::new(Body::from(buf));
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
        return Ok(resp);
    }

    let bytes = tokio::fs::read(&file_path)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut resp = Response::new(Body::from(bytes));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(val) = HeaderValue::from_str(&total_len.to_string()) {
        h.insert(header::CONTENT_LENGTH, val);
    }
    Ok(resp)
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

    tokio::task::spawn_blocking(move || {
        let mut lib = Library::open(&lib_path)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let device_id = authenticate_request(&lib, &headers)?;
        let resp = apply_ops(&mut lib, &device_id, &req.ops)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(resp))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}
