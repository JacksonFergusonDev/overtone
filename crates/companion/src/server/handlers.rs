//! HTTP route handlers, authentication, and typed API error mapping.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use axum::Json;
use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use overtone_library::Library;
use overtone_model::{AudioFormat, DeviceId, RemoteTrackId, Secret, TrackId, now_millis};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use super::ServerState;
use super::catalog_cache::{CachedCatalog, accepts_gzip, gzip, json_response};
use crate::CompanionError;
use crate::catalog::{apply_ops, export_catalog, own_track_id};
use crate::protocol::{
    AudioQuery, CATALOG_FORMATS, HealthResponse, IdentityResponse, MusicMapResponse,
    OpsBatchRequest, OpsBatchResponse, PROTOCOL_VERSION, PairRequest, PairResponse,
    SetSheetsResponse,
};
use crate::set_sheets::export_set_sheets;
use crate::token::{MAX_PAIRING_ATTEMPTS, generate_token, hash_token};
use crate::transcode::{AudioSource, TranscodeCache, needs_transcode, resolve_audio_file};

/// Typed HTTP error preserving exact `(StatusCode, String)` responses.
pub(super) struct ApiError(StatusCode, String);

impl ApiError {
    fn internal(err: impl std::fmt::Display) -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
    }

    fn unauthorized(msg: impl Into<String>) -> Self {
        Self(StatusCode::UNAUTHORIZED, msg.into())
    }

    fn not_found(msg: impl Into<String>) -> Self {
        Self(StatusCode::NOT_FOUND, msg.into())
    }

    fn conflict(msg: impl Into<String>) -> Self {
        Self(StatusCode::CONFLICT, msg.into())
    }

    fn service_unavailable(msg: impl Into<String>) -> Self {
        Self(StatusCode::SERVICE_UNAVAILABLE, msg.into())
    }

    fn from_audio(err: &CompanionError) -> Self {
        let status = match err {
            CompanionError::SourceChanging(_) => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self(status, err.to_string())
    }

    fn from_ops(err: &CompanionError) -> Self {
        let status = match err {
            CompanionError::Library(lib_err) if lib_err.is_transient() => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self(status, err.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

impl From<overtone_library::LibraryError> for ApiError {
    fn from(err: overtone_library::LibraryError) -> Self {
        Self::internal(err)
    }
}

impl From<CompanionError> for ApiError {
    fn from(err: CompanionError) -> Self {
        Self::internal(err)
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(err: serde_json::Error) -> Self {
        Self::internal(err)
    }
}

impl From<std::io::Error> for ApiError {
    fn from(err: std::io::Error) -> Self {
        Self::internal(err)
    }
}

impl From<tokio::task::JoinError> for ApiError {
    fn from(err: tokio::task::JoinError) -> Self {
        Self::internal(err)
    }
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<Secret> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    raw.strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(Secret::new)
}

fn authenticate_request(lib: &Library, headers: &HeaderMap) -> Result<DeviceId, ApiError> {
    let token = extract_bearer_token(headers)
        .ok_or_else(|| ApiError::unauthorized("missing bearer token"))?;
    let hashed = hash_token(&token);
    let server = lib.companion_server();
    let device = server
        .find_active_companion_device_by_token_hash(&hashed)?
        .ok_or_else(|| ApiError::unauthorized("invalid or revoked token"))?;
    let _ = server.touch_companion_device(&device.device_id);
    Ok(device.device_id)
}

pub(super) async fn handle_pair(
    State(state): State<ServerState>,
    Json(req): Json<PairRequest>,
) -> Result<Json<PairResponse>, ApiError> {
    let req_code = req.code.clone();
    if req
        .host_id
        .as_ref()
        .is_some_and(|id| *id != state.config.host_id)
    {
        return Err(ApiError::conflict(format!(
            "this is {}, not the desktop asked for",
            state.config.host_name
        )));
    }
    let device_name = req.device_name.trim().to_string();
    let device_name = if device_name.is_empty() {
        "Android Companion".to_string()
    } else {
        device_name
    };
    let device_id = DeviceId::new(Uuid::new_v4().to_string());
    let token = generate_token();
    let token_hash = hash_token(&token);
    let lib_path = state.config.library_path.clone();
    let previous_hash = req.previous_token.as_ref().map(hash_token);
    let device_id_clone = device_id.clone();

    let paired = tokio::task::spawn_blocking(move || -> Result<bool, ApiError> {
        let lib = Library::open(&lib_path)?;
        let ok = lib.transaction(|lib| {
            let server = lib.companion_server();
            let matched =
                server.redeem_companion_pairing(&req_code, now_millis(), MAX_PAIRING_ATTEMPTS)?;
            if !matched {
                // Return Ok(false) so the transaction commits the incremented
                // failed-attempt count (or deletion of an expired/exhausted code).
                return Ok::<_, overtone_library::LibraryError>(false);
            }
            let old = match previous_hash {
                Some(hash) => server.find_active_companion_device_by_token_hash(&hash)?,
                None => None,
            };
            // A phone that pairs again keeps the name it was given first.
            let name = old.as_ref().map_or(&device_name, |device| &device.name);
            server.insert_companion_device(&device_id_clone, name, &token_hash)?;
            if let Some(old) = old {
                server.revoke_companion_device(&old.device_id)?;
            }
            Ok(true)
        })?;
        Ok(ok)
    })
    .await??;

    if !paired {
        return Err(ApiError::unauthorized("invalid or expired pairing code"));
    }

    Ok(Json(PairResponse {
        host_id: state.config.host_id.clone(),
        host_name: state.config.host_name.clone(),
        device_id,
        token,
    }))
}

pub(super) async fn handle_identity(State(state): State<ServerState>) -> Json<IdentityResponse> {
    Json(IdentityResponse {
        host_id: state.config.host_id.clone(),
    })
}

pub(super) async fn handle_health(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Result<Json<HealthResponse>, ApiError> {
    let lib_path = state.config.library_path.clone();
    let host_id = state.config.host_id.clone();
    let host_name = state.config.host_name.clone();

    tokio::task::spawn_blocking(move || {
        let lib = Library::open(&lib_path)?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let summary = lib.summary()?;
        let server_rev = lib.companion_server().companion_server_rev()?;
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
    .await?
}

#[derive(Debug, Deserialize)]
pub(super) struct CatalogQuery {
    #[serde(default)]
    since_rev: u64,
    /// The catalog epoch `since_rev` belongs to, from a client that has one.
    epoch: Option<String>,
    /// See [`CATALOG_FORMATS`]. Missing from apps that predate it.
    formats: Option<String>,
}

pub(super) async fn handle_catalog(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Query(query): Query<CatalogQuery>,
) -> Result<Response, ApiError> {
    let lib_path = state.config.library_path.clone();
    let host_id = state.config.host_id.clone();
    let cache = Arc::clone(&state.catalog_cache);
    let builds = Arc::clone(&state.catalog_builds);
    let marker = state.config.epoch_marker.clone();
    let wants_gzip = accepts_gzip(&headers);

    tokio::task::spawn_blocking(move || {
        let lib = Library::open(&lib_path)?;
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
        crate::epoch::check_client(&lib, marker.as_deref(), seen)?;
        // A revision means something only in its own epoch.
        let same_epoch = |epoch: &str| query.epoch.as_deref().is_none_or(|sent| sent == epoch);
        let record_served = |epoch: &str, rev: u64| {
            if let Some(marker) = &marker {
                crate::epoch::record_served(marker, epoch, rev);
            }
        };

        // Nothing new: a small answer, not worth caching.
        let server = lib.companion_server();
        let rev = server.companion_server_rev()?;
        let epoch = server.companion_catalog_epoch()?;
        if query.since_rev > 0 && query.since_rev == rev && same_epoch(&epoch) {
            let unchanged = export_catalog(&lib, &host_id, query.since_rev)?;
            // The epoch could have changed since it was read above.
            if same_epoch(&unchanged.catalog_epoch) {
                record_served(&unchanged.catalog_epoch, unchanged.server_rev);
                let json = serde_json::to_vec(&unchanged)?;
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
            let rev = server.companion_server_rev()?;
            let epoch = server.companion_catalog_epoch()?;
            let cached = {
                // Held while building, so requests that arrive together share
                // one build instead of each reading the whole library.
                let mut slot = cache
                    .lock()
                    .map_err(|_| ApiError::internal("catalog cache lock poisoned"))?;
                if let Some(hit) = slot.as_ref().filter(|c| c.rev == rev && c.epoch == epoch) {
                    Arc::clone(hit)
                } else {
                    let catalog = export_catalog(&lib, &host_id, 0)?;
                    builds.fetch_add(1, Ordering::Relaxed);
                    let built = Arc::new(CachedCatalog {
                        rev: catalog.server_rev,
                        epoch: catalog.catalog_epoch.clone(),
                        json: serde_json::to_vec(&catalog)?.into(),
                        gzip: OnceLock::new(),
                        legacy: OnceLock::new(),
                    });
                    *slot = Some(Arc::clone(&built));
                    built
                }
            };
            let current = server.companion_catalog_epoch()?;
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
            cached.legacy()?
        };
        Ok(if wants_gzip {
            json_response(cached.gzipped(), true)
        } else {
            json_response(cached.json.clone(), false)
        })
    })
    .await?
}

pub(super) async fn handle_waveform(
    State(state): State<ServerState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<RemoteTrackId>,
) -> Result<Response, ApiError> {
    let lib_path = state.config.library_path.clone();

    let data = tokio::task::spawn_blocking(move || -> Result<Option<Vec<u8>>, ApiError> {
        let lib = Library::open(&lib_path)?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let stored = lib.waveform(own_track_id(id))?;
        Ok(stored.map(|w| w.data))
    })
    .await??;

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
pub(super) async fn handle_music_map(
    State(state): State<ServerState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<RemoteTrackId>,
) -> Result<Response, ApiError> {
    let lib_path = state.config.library_path.clone();
    let wants_gzip = accepts_gzip(&headers);

    let body = tokio::task::spawn_blocking(move || -> Result<Option<Vec<u8>>, ApiError> {
        let lib = Library::open(&lib_path)?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let Some(stored) = lib.music_map(own_track_id(id))? else {
            return Ok(None);
        };
        let current_audio = lib.track(own_track_id(id))?.audio_hash;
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
        let json = serde_json::to_vec(&response)?;
        Ok(Some(json))
    })
    .await??;

    let Some(json) = body else {
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    Ok(if wants_gzip {
        json_response(gzip(&json), true)
    } else {
        json_response(json.into(), false)
    })
}

struct PreparedAudio {
    path: PathBuf,
    format: Option<AudioFormat>,
    sample_rate_hz: Option<u32>,
    audio_hash: Option<String>,
    track_id: TrackId,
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

pub(super) async fn handle_audio(
    State(state): State<ServerState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<RemoteTrackId>,
    Query(query): Query<AudioQuery>,
) -> Result<Response, ApiError> {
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
        let lib = Library::open(&lib_path)?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let track = lib
            .track(own_track_id(id))
            .map_err(|_| ApiError::not_found(format!("track {id} not found")))?;
        let source = PathBuf::from(&track.path);
        if !source.is_file() {
            return Err(ApiError::not_found(format!(
                "audio file for track {id} is missing"
            )));
        }
        let audio = AudioSource {
            path: &source,
            format: track.properties.format,
            sample_rate_hz: track.properties.sample_rate_hz,
            audio_hash: track.audio_hash.as_deref(),
            track_id: track.id,
            file_size: track.file_size,
            modified_at: track.modified_at,
        };
        // A transcode kept from the scanned audio is still that audio.
        let audio = if needs_transcode(&audio, query.quality, &cache_for_prepare) {
            audio.on_disk().map_err(|err| ApiError::from_audio(&err))?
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
                .map_err(|err| ApiError::from_audio(&err))?;
            Ok(AudioResolution::Ready(path, mime))
        }
    })
    .await??;

    let (file_path, content_type) = match resolution {
        AudioResolution::Ready(path, mime) => (path, mime),
        AudioResolution::NeedsTranscode(prepared) => {
            // Acquire the transcode permit asynchronously before entering
            // `spawn_blocking`, so blocking pool threads are never pinned
            // waiting on permits. Closed means the server is stopping.
            let permit = Arc::clone(&state.transcode_permits)
                .acquire_owned()
                .await
                .map_err(|_| ApiError::service_unavailable("the server is stopping"))?;
            // Hold `permit` inside `spawn_blocking` while ffmpeg runs.
            // `resolve_audio_file` checks the cache again, so a request that
            // waited behind an encode of the same track reuses it.
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                resolve_audio_file(&prepared.as_source(), query.quality, &cache)
                    .map_err(|err| ApiError::from_audio(&err))
            })
            .await??
        }
    };

    let mut file = tokio::fs::File::open(&file_path).await?;
    let meta = file.metadata().await?;
    let total_len = meta.len();
    let etag = file_etag(&meta);

    // The rest of a file that has changed since the start was sent does not
    // belong to that start, so then the whole file goes out.
    let range_applies = if_range.is_none() || if_range == etag;
    if let Some(range_raw) = range_header.filter(|_| range_applies)
        && let Some((start, end)) = parse_byte_range(&range_raw, total_len)
    {
        let chunk_len = end.saturating_sub(start).saturating_add(1);
        file.seek(std::io::SeekFrom::Start(start)).await?;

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

/// Every planned set, gzipped when the phone accepts it.
pub(super) async fn handle_set_sheets(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let lib_path = state.config.library_path.clone();
    let wants_gzip = accepts_gzip(&headers);
    let json = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, ApiError> {
        let lib = Library::open(&lib_path)?;
        let _device_id = authenticate_request(&lib, &headers)?;
        let sheets = export_set_sheets(&lib)?;
        Ok(serde_json::to_vec(&SetSheetsResponse { sheets })?)
    })
    .await??;
    Ok(if wants_gzip {
        json_response(gzip(&json), true)
    } else {
        json_response(json.into(), false)
    })
}

pub(super) async fn handle_ops(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<OpsBatchRequest>,
) -> Result<Json<OpsBatchResponse>, ApiError> {
    let lib_path = state.config.library_path.clone();
    let marker = state.config.epoch_marker.clone();

    tokio::task::spawn_blocking(move || {
        let mut lib = Library::open(&lib_path)?;
        let device_id = authenticate_request(&lib, &headers)?;
        // A busy database fails the whole batch. The phone keeps its queue and
        // sends it again; ops that did land are recognized by their ID.
        // Before any op: a sender that saw more than this host has proves the
        // database went back, and the Vibe IDs in its ops are then not to be
        // trusted (`apply_ops` finds its Vibes by slug).
        let seen = match (&req.catalog_epoch, req.last_rev) {
            (Some(epoch), Some(rev)) if rev > 0 => Some(crate::epoch::Seen { epoch, rev }),
            _ => None,
        };
        crate::epoch::check_client(&lib, marker.as_deref(), seen)
            .map_err(|err| ApiError::from_ops(&err))?;
        let resp = apply_ops(&mut lib, &device_id, &req).map_err(|err| ApiError::from_ops(&err))?;
        Ok(Json(resp))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_byte_ranges() {
        assert_eq!(parse_byte_range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(parse_byte_range("bytes=2-4", 10), Some((2, 4)));
        assert_eq!(parse_byte_range("bytes=2-99", 10), Some((2, 9)));
        assert_eq!(parse_byte_range("bytes=10-", 10), None);
        assert_eq!(parse_byte_range("bytes=0-", 0), None);
    }
}
