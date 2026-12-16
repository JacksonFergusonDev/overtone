//! Desktop-to-mobile companion sync commands (host server lifecycle on desktop
//! and pairing/sync/offline-pinning client on mobile).

use std::path::Path;

use overtone_companion::{
    CompanionClient, CompanionOp, PairingPayload, SyncSummary, ensure_track_cached,
    evict_cache_if_needed, sync_with_host,
};
use overtone_core::CoreError;
use overtone_core::library::{CompanionAudioQuality, CompanionDevice, CompanionHost, Library};
use overtone_core::model::TrackId;
use serde::{Deserialize, Serialize};
use tauri::State;
use ts_rs::TS;
use uuid::Uuid;

use super::join_error;
use crate::error::CommandError;
use crate::state::AppState;

const HOST_ID_SETTING_KEY: &str = "companion_host_id";
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const DEFAULT_COMPANION_PORT: u16 = 4242;

/// Status of the desktop companion HTTP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionServerStatus {
    pub running: bool,
    pub port: Option<u16>,
    pub host_id: String,
    pub host_name: String,
    pub urls: Vec<String>,
    pub devices: Vec<CompanionDevice>,
    pub transcode_available: bool,
}

/// Summary of one paired desktop host on mobile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionHostSummary {
    pub host: CompanionHost,
    pub pending_ops: u64,
    pub cache_bytes: u64,
    pub pinned_vibes: Vec<String>,
}

/// Status of paired desktop hosts on mobile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionClientStatus {
    pub hosts: Vec<CompanionHostSummary>,
}

/// Summary of downloading pinned offline Vibe tracks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionDownloadSummary {
    pub downloaded: usize,
    pub failed: usize,
    pub cache_bytes: u64,
}

fn ensure_host_id(library: &Library) -> Result<String, CoreError> {
    if let Some(existing) = library.setting::<String>(HOST_ID_SETTING_KEY)?
        && !existing.is_empty()
    {
        return Ok(existing);
    }
    let id = Uuid::new_v4().to_string();
    library.set_setting(HOST_ID_SETTING_KEY, &id)?;
    Ok(id)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn default_host_name() -> String {
    sysinfo::System::host_name()
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Overtone Desktop".to_string())
}

/// Records a global Vibe mutation (`VibeCreate`, `VibeRename`, `VibeDelete`)
/// into the outbox for every paired desktop host, and bumps the desktop
/// companion revision counter so mobile clients see local edits.
pub(crate) fn record_global_op(library: &Library, op: &CompanionOp) {
    let _ = library.bump_companion_server_rev();
    let Ok(hosts) = library.list_companion_hosts() else {
        return;
    };
    if hosts.is_empty() {
        return;
    }
    let Ok(payload) = serde_json::to_string(op) else {
        return;
    };
    for host in hosts {
        let op_id = Uuid::new_v4().to_string();
        let _ = library.enqueue_companion_op(&op_id, &host.host_id, op.kind_str(), &payload);
    }
}

/// Records a track-scoped mutation into the companion outbox if `track_id`
/// belongs to a paired desktop host, and bumps the desktop revision counter.
pub(crate) fn record_track_op<F>(library: &Library, track_id: TrackId, build_op: F)
where
    F: FnOnce(i64) -> CompanionOp,
{
    let _ = library.bump_companion_server_rev();
    let Ok(Some(ct)) = library.companion_track_by_local_id(track_id) else {
        return;
    };
    let op = build_op(ct.remote_track_id);
    if let Ok(payload) = serde_json::to_string(&op) {
        let op_id = Uuid::new_v4().to_string();
        let _ = library.enqueue_companion_op(&op_id, &ct.host_id, op.kind_str(), &payload);
    }
}

/// Resolves a track's local audio path, downloading it into `companion_cache_dir`
/// on demand if it is an uncached companion track.
pub(crate) fn resolve_playable_path(
    library_path: &Path,
    cache_dir: &Path,
    track_id: TrackId,
    fallback_path: std::path::PathBuf,
) -> Result<std::path::PathBuf, CommandError> {
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let Some(ct) = library
        .companion_track_by_local_id(track_id)
        .map_err(CoreError::from)?
    else {
        return Ok(fallback_path);
    };
    let Some(host) = library
        .companion_host(&ct.host_id)
        .map_err(CoreError::from)?
    else {
        return Ok(fallback_path);
    };
    ensure_track_cached(&library, &host, track_id, cache_dir)
        .map_err(|err| CommandError::io(err.to_string()))
}

// --- Desktop server commands ---

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn current_server_status(state: &AppState) -> Result<CompanionServerStatus, CommandError> {
    let (host_id, devices) = state.with_library(|library| {
        let host_id = ensure_host_id(library)?;
        let devices = library.list_companion_devices()?;
        Ok((host_id, devices))
    })?;
    let host_name = default_host_name();
    let (running, port, urls) = {
        let guard = state
            .companion_server()
            .lock()
            .map_err(|_| CommandError::internal("companion server lock poisoned"))?;
        match guard.as_ref() {
            Some(handle) => (
                true,
                Some(handle.port()),
                overtone_companion::server::reachable_urls(handle.port()),
            ),
            None => (false, None, Vec::new()),
        }
    };
    let transcode_available = overtone_core::ffmpeg::Ffmpeg::locate().is_ok();
    Ok(CompanionServerStatus {
        running,
        port,
        host_id,
        host_name,
        urls,
        devices,
        transcode_available,
    })
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn mobile_server_unavailable() -> CommandError {
    CommandError::unavailable(
        "The companion host server runs on Overtone desktop; pair this phone with your Mac instead.",
    )
}

#[tauri::command]
pub async fn companion_server_status(
    state: State<'_, AppState>,
) -> Result<CompanionServerStatus, CommandError> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        current_server_status(&state)
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = state;
        Err(mobile_server_unavailable())
    }
}

#[tauri::command]
pub async fn companion_start_server(
    state: State<'_, AppState>,
    port: Option<u16>,
) -> Result<CompanionServerStatus, CommandError> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        {
            let guard = state
                .companion_server()
                .lock()
                .map_err(|_| CommandError::internal("companion server lock poisoned"))?;
            if guard.is_some() {
                drop(guard);
                return current_server_status(&state);
            }
        }

        let host_id = state.with_library(|library| ensure_host_id(library))?;
        let host_name = default_host_name();
        let desired_port = port.unwrap_or(DEFAULT_COMPANION_PORT);
        let base_config = |bind_port: u16| overtone_companion::CompanionServerConfig {
            library_path: state.library_path().to_path_buf(),
            host_id: host_id.clone(),
            host_name: host_name.clone(),
            transcode_cache_dir: state.companion_transcode_dir().to_path_buf(),
            bind_addr: std::net::SocketAddr::from(([0, 0, 0, 0], bind_port)),
        };

        let handle = match overtone_companion::start_server(base_config(desired_port)).await {
            Ok(h) => h,
            Err(_) if port.is_none() => overtone_companion::start_server(base_config(0))
                .await
                .map_err(|e| CommandError::io(e.to_string()))?,
            Err(e) => return Err(CommandError::io(e.to_string())),
        };

        {
            let mut guard = state
                .companion_server()
                .lock()
                .map_err(|_| CommandError::internal("companion server lock poisoned"))?;
            *guard = Some(handle);
        }

        current_server_status(&state)
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (state, port);
        Err(mobile_server_unavailable())
    }
}

#[tauri::command]
pub async fn companion_stop_server(
    state: State<'_, AppState>,
) -> Result<CompanionServerStatus, CommandError> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if let Ok(mut guard) = state.companion_server().lock()
            && let Some(handle) = guard.take()
        {
            handle.shutdown();
        }
        current_server_status(&state)
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = state;
        Err(mobile_server_unavailable())
    }
}

#[tauri::command]
pub async fn companion_create_pairing(
    state: State<'_, AppState>,
) -> Result<PairingPayload, CommandError> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let already_running = state
            .companion_server()
            .lock()
            .map_err(|_| CommandError::internal("companion server lock poisoned"))?
            .is_some();
        if !already_running {
            let _ = companion_start_server(state.clone(), None).await?;
        }
        let guard = state
            .companion_server()
            .lock()
            .map_err(|_| CommandError::internal("companion server lock poisoned"))?;
        let handle = guard
            .as_ref()
            .ok_or_else(|| CommandError::internal("companion server not running"))?;
        Ok(handle.create_pairing())
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = state;
        Err(mobile_server_unavailable())
    }
}

#[tauri::command(async)]
pub fn companion_revoke_device(
    state: State<'_, AppState>,
    device_id: String,
) -> Result<bool, CommandError> {
    state.with_library(|library| Ok(library.revoke_companion_device(&device_id)?))
}

// --- Client commands (mobile + desktop tests) ---

#[tauri::command(async)]
pub fn companion_status(state: State<'_, AppState>) -> Result<CompanionClientStatus, CommandError> {
    state.with_library(|library| {
        let hosts = library.list_companion_hosts()?;
        let mut summaries = Vec::with_capacity(hosts.len());
        for host in hosts {
            let pending_ops = library.companion_outbox_count(&host.host_id)?;
            let cache_bytes = library.companion_cache_total_bytes(&host.host_id)?;
            let pinned_vibes = library
                .list_pinned_companion_vibes(&host.host_id)?
                .into_iter()
                .map(|p| p.vibe_slug)
                .collect();
            summaries.push(CompanionHostSummary {
                host,
                pending_ops,
                cache_bytes,
                pinned_vibes,
            });
        }
        Ok(CompanionClientStatus { hosts: summaries })
    })
}

#[tauri::command]
pub async fn companion_pair(
    state: State<'_, AppState>,
    base_url: String,
    code: String,
    device_name: String,
) -> Result<SyncSummary, CommandError> {
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let pair_resp = CompanionClient::pair(&base_url, &code, &device_name)
            .map_err(|err| CommandError::io(err.to_string()))?;
        let mut library = Library::open(&library_path).map_err(CoreError::from)?;
        let host = library
            .upsert_companion_host(
                &pair_resp.host_id,
                &pair_resp.host_name,
                base_url.trim_end_matches('/'),
                &pair_resp.token,
            )
            .map_err(CoreError::from)?;
        sync_with_host(&mut library, &host).map_err(|err| CommandError::io(err.to_string()))
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command(async)]
pub fn companion_unpair(state: State<'_, AppState>, host_id: String) -> Result<bool, CommandError> {
    let cache_dir = state.companion_cache_dir().join(&host_id);
    let deleted = state.with_library(|library| Ok(library.delete_companion_host(&host_id)?))?;
    if cache_dir.is_dir() {
        let _ = std::fs::remove_dir_all(cache_dir);
    }
    Ok(deleted)
}

#[tauri::command]
pub async fn companion_sync(
    state: State<'_, AppState>,
    host_id: String,
) -> Result<SyncSummary, CommandError> {
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let mut library = Library::open(&library_path).map_err(CoreError::from)?;
        let host = library
            .companion_host(&host_id)
            .map_err(CoreError::from)?
            .ok_or_else(|| CommandError::io(format!("paired host '{host_id}' not found")))?;
        sync_with_host(&mut library, &host).map_err(|err| CommandError::io(err.to_string()))
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command(async)]
pub fn companion_set_prefs(
    state: State<'_, AppState>,
    host_id: String,
    audio_quality: CompanionAudioQuality,
    cache_limit_mb: u64,
) -> Result<CompanionHost, CommandError> {
    state.with_library(|library| {
        library.update_companion_host_prefs(&host_id, audio_quality, cache_limit_mb)?;
        let host = library.companion_host(&host_id)?.ok_or_else(|| {
            CoreError::Library(overtone_core::library::LibraryError::NotFoundByName {
                kind: "companion host",
                name: host_id.clone(),
            })
        })?;
        let _ = evict_cache_if_needed(library, &host);
        Ok(host)
    })
}

#[tauri::command(async)]
pub fn companion_pin_vibe(
    state: State<'_, AppState>,
    host_id: String,
    vibe_slug: String,
    pinned: bool,
) -> Result<Vec<String>, CommandError> {
    state.with_library(|library| {
        if pinned {
            library.pin_companion_vibe(&host_id, &vibe_slug)?;
        } else {
            let _ = library.unpin_companion_vibe(&host_id, &vibe_slug)?;
        }
        Ok(library
            .list_pinned_companion_vibes(&host_id)?
            .into_iter()
            .map(|p| p.vibe_slug)
            .collect())
    })
}

#[tauri::command]
pub async fn companion_download_pinned(
    state: State<'_, AppState>,
    host_id: String,
) -> Result<CompanionDownloadSummary, CommandError> {
    let library_path = state.library_path().to_path_buf();
    let cache_dir = state.companion_cache_dir().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        let host = library
            .companion_host(&host_id)
            .map_err(CoreError::from)?
            .ok_or_else(|| CommandError::io(format!("paired host '{host_id}' not found")))?;
        let pending = library
            .list_unfetched_pinned_tracks(&host_id, host.audio_quality)
            .map_err(CoreError::from)?;
        let mut downloaded = 0usize;
        let mut failed = 0usize;
        for ct in pending {
            match ensure_track_cached(&library, &host, ct.track_id, &cache_dir) {
                Ok(_) => downloaded += 1,
                Err(_) => failed += 1,
            }
        }
        let cache_bytes = library
            .companion_cache_total_bytes(&host_id)
            .map_err(CoreError::from)?;
        Ok(CompanionDownloadSummary {
            downloaded,
            failed,
            cache_bytes,
        })
    })
    .await
    .map_err(|err| join_error(&err))?
}
