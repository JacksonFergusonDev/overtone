//! Companion sync client commands (pairing, catalog sync, offline pinning,
//! and desktop track-map fetching).

use std::path::Path;
use std::time::Duration;

use overtone_companion::{
    CompanionClient, CompanionError, MapFetch, PairRequest, SyncSummary, ensure_track_cached,
    evict_cache_if_needed, pinned_tracks_to_download, sync_with_host,
};
use overtone_core::library::{
    CompanionAudioQuality, CompanionHost, CompanionRejectedOp, CompanionSetSheets, Library,
    MapVersion,
};
use overtone_core::model::{HostId, TrackId};
use overtone_core::{CoreError, music_map};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime, State};
use ts_rs::TS;

use super::{normalize_address, resolve_playable_path};
use crate::commands::join_error;
use crate::error::CommandError;
use crate::state::AppState;

/// Summary of one paired desktop host on mobile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionHostSummary {
    pub host: CompanionHost,
    pub pending_ops: u64,
    pub cache_bytes: u64,
    pub pinned_vibes: Vec<String>,
    /// Edits the desktop turned down in the last 30 days, newest first.
    pub rejected_ops: Vec<CompanionRejectedOp>,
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
    /// Why the last failed track failed.
    pub error: Option<String>,
    /// Pinned tracks that now use the desktop's map.
    pub maps_fetched: usize,
}

#[tauri::command(async)]
pub fn companion_status(state: State<'_, AppState>) -> Result<CompanionClientStatus, CommandError> {
    state.with_library(|library| {
        let hosts = library.companion_client().list_companion_hosts()?;
        let mut summaries = Vec::with_capacity(hosts.len());
        for host in hosts {
            let pending_ops = library
                .companion_client()
                .companion_outbox_count(&host.host_id)?;
            let cache_bytes = library
                .companion_client()
                .companion_cache_total_bytes(&host.host_id)?;
            let pinned_vibes = library
                .companion_client()
                .list_pinned_companion_vibes(&host.host_id)?
                .into_iter()
                .map(|p| p.vibe_slug)
                .collect();
            let rejected_ops = library
                .companion_client()
                .list_rejected_companion_ops()?
                .into_iter()
                .filter(|op| op.host_id == host.host_id)
                .collect();
            summaries.push(CompanionHostSummary {
                host,
                pending_ops,
                cache_bytes,
                pinned_vibes,
                rejected_ops,
            });
        }
        Ok(CompanionClientStatus { hosts: summaries })
    })
}

/// The planned sets kept from each paired desktop.
#[tauri::command(async)]
pub fn companion_set_sheets(
    state: State<'_, AppState>,
) -> Result<Vec<CompanionSetSheets>, CommandError> {
    state.with_library(|library| Ok(library.companion_client().companion_set_sheets()?))
}

/// Removes one turned-down edit from the list.
#[tauri::command(async)]
pub fn companion_dismiss_rejected_op(
    state: State<'_, AppState>,
    id: i64,
) -> Result<bool, CommandError> {
    state.with_library(|library| {
        Ok(library
            .companion_client()
            .delete_rejected_companion_op(id)?)
    })
}

#[tauri::command]
pub async fn companion_pair(
    state: State<'_, AppState>,
    base_urls: Vec<String>,
    code: String,
    device_name: String,
    host_id: Option<HostId>,
) -> Result<SyncSummary, CommandError> {
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        pair(
            &library_path,
            &base_urls,
            &code,
            &device_name,
            host_id.as_ref(),
        )
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Pairs at the first address that works. With `host_id`, only that desktop
/// will do, and the phone's earlier pairing with it is replaced.
pub(super) fn pair(
    library_path: &Path,
    addresses: &[String],
    code: &str,
    device_name: &str,
    host_id: Option<&HostId>,
) -> Result<SyncSummary, CommandError> {
    let mut library = Library::open(library_path).map_err(CoreError::from)?;
    let previous = match host_id {
        Some(id) => library
            .companion_client()
            .companion_host(id)
            .map_err(CoreError::from)?,
        None => None,
    };
    let base_urls: Vec<String> = addresses.iter().map(|a| normalize_address(a)).collect();
    let (base_url, pair_resp) = CompanionClient::pair_at_any(
        &base_urls,
        &PairRequest {
            code: code.trim().to_string(),
            device_name: device_name.to_string(),
            host_id: host_id.cloned(),
            previous_token: previous.map(|host| host.token),
        },
    )
    .map_err(|err| CommandError::io(err.to_string()))?;
    let host = library
        .companion_client()
        .upsert_companion_host(
            &pair_resp.host_id,
            &pair_resp.host_name,
            &base_url,
            &pair_resp.token,
        )
        .map_err(CoreError::from)?;
    sync_with_host(&mut library, &host).map_err(|err| CommandError::io(err.to_string()))
}

/// Points a pairing at the desktop's new address, once the desktop there has
/// answered as the paired one. Cached audio, pins, and queued edits stay.
#[tauri::command]
pub async fn companion_set_address(
    state: State<'_, AppState>,
    host_id: HostId,
    base_url: String,
) -> Result<CompanionHost, CommandError> {
    let library_path = state.library_path().to_path_buf();
    let id = host_id.clone();
    let updated =
        tauri::async_runtime::spawn_blocking(move || set_address(&library_path, &id, &base_url))
            .await
            .map_err(|err| join_error(&err))??;
    state.clear_companion_host_unreachable(&host_id);
    Ok(updated)
}

pub(super) fn set_address(
    library_path: &Path,
    host_id: &HostId,
    address: &str,
) -> Result<CompanionHost, CommandError> {
    let base_url = normalize_address(address);
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let host = paired_host(&library, host_id)?;
    let found = CompanionClient::new(&base_url, &host.token)
        .health()
        .map_err(|err| CommandError::io(err.to_string()))?;
    if found.host_id != *host_id {
        return Err(CommandError::io(format!(
            "{base_url} is {}, not {}",
            found.host_name, host.name
        )));
    }
    library
        .companion_client()
        .update_companion_host_address(host_id, &base_url)
        .map_err(CoreError::from)?;
    paired_host(&library, host_id)
}

pub(super) fn paired_host(
    library: &Library,
    host_id: &HostId,
) -> Result<CompanionHost, CommandError> {
    library
        .companion_client()
        .companion_host(host_id)
        .map_err(CoreError::from)?
        .ok_or_else(|| CommandError::io(format!("paired host '{host_id}' not found")))
}

/// The map versions a phone keeps from its desktop, best first: Apple's
/// Music Understanding, then Overtone's own analysis.
const DESKTOP_MAPS: [MapVersion<'static>; 2] =
    [music_map::MAP_VERSION, music_map::LOCAL_MAP_VERSION];

/// How long a desktop that couldn't be reached is left alone before a map is
/// asked of it again, so opening tracks away from home doesn't wait on it
/// each time.
const UNREACHABLE_PAUSE: Duration = Duration::from_mins(1);

/// Fetches the paired desktop's map for `track_id` when the catalog lists one
/// this phone hasn't fetched, so a track mapped by Music Understanding on the
/// Mac gets the Mac's sections and drops. Blocks on the network; call it off
/// the main thread. Does nothing for a local track. A failure is logged and
/// leaves the phone's own map in use.
pub(crate) fn fetch_desktop_music_map(state: &AppState, track_id: TrackId) {
    let due = state.with_library(|library| {
        Ok(library
            .companion_client()
            .companion_track_by_local_id(track_id)?
            .and_then(|track| {
                (track.remote_music_map_at.is_some()
                    && track.remote_music_map_at != track.music_map_fetched_at)
                    .then_some(track.host_id)
            }))
    });
    let Ok(Some(host_id)) = due else {
        return;
    };
    if state.is_companion_host_paused(&host_id, UNREACHABLE_PAUSE) {
        return;
    }
    // Its own connection, so the network wait holds up no other command.
    let library = match Library::open(state.library_path()) {
        Ok(library) => library,
        Err(err) => {
            log::warn!("Couldn't open the library to fetch a track map: {err}");
            return;
        }
    };
    match overtone_companion::fetch_music_map(&library, track_id, &DESKTOP_MAPS) {
        Ok(MapFetch::Stored) => state.note_changed_music_maps([track_id]),
        Ok(_) => {}
        Err(err @ (CompanionError::Http(_) | CompanionError::Unauthorized)) => {
            state.mark_companion_host_unreachable(host_id);
            log::warn!(
                "Couldn't fetch track {}'s map from the desktop: {err}",
                track_id.0
            );
        }
        Err(err) => {
            log::warn!(
                "Couldn't fetch track {}'s map from the desktop: {err}",
                track_id.0
            );
        }
    }
}

/// Downloads a paired desktop's track if it isn't cached, so a following
/// `player_load` starts at once. Returns right away for a local track.
#[tauri::command]
pub async fn companion_prepare_track(
    state: State<'_, AppState>,
    track_id: TrackId,
) -> Result<(), CommandError> {
    let library_path = state.library_path().to_path_buf();
    let cache_dir = state.companion_cache_dir().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        resolve_playable_path(
            &library_path,
            &cache_dir,
            track_id,
            std::path::PathBuf::new(),
        )
        .map(|_| ())
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command(async)]
pub fn companion_unpair(state: State<'_, AppState>, host_id: HostId) -> Result<bool, CommandError> {
    unpair(&state, &host_id)
}

/// Forgets a desktop and deletes the audio kept from it. The desktop chose
/// `host_id`, so it only names a folder if it is a plain name; an ID stored
/// before pairing checked that is still forgotten.
pub(super) fn unpair(state: &AppState, host_id: &HostId) -> Result<bool, CommandError> {
    let deleted = state
        .with_library(|library| Ok(library.companion_client().delete_companion_host(host_id)?))?;
    state.clear_companion_host_unreachable(host_id);
    if deleted && overtone_companion::is_plain_host_id(host_id) {
        let _ = std::fs::remove_dir_all(state.companion_cache_dir().join(host_id.as_str()));
    }
    Ok(deleted)
}

#[tauri::command]
pub async fn companion_sync(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<SyncSummary, CommandError> {
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let mut library = Library::open(&library_path).map_err(CoreError::from)?;
        let host = paired_host(&library, &host_id)?;
        sync_with_host(&mut library, &host).map_err(|err| CommandError::io(err.to_string()))
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command(async)]
pub fn companion_set_prefs(
    state: State<'_, AppState>,
    host_id: HostId,
    audio_quality: CompanionAudioQuality,
    cache_limit_mb: u64,
) -> Result<CompanionHost, CommandError> {
    state.with_library(|library| {
        library.companion_client().update_companion_host_prefs(
            &host_id,
            audio_quality,
            cache_limit_mb,
        )?;
        let host = library
            .companion_client()
            .companion_host(&host_id)?
            .ok_or_else(|| {
                CoreError::Library(overtone_core::library::LibraryError::NotFoundByName {
                    kind: "companion host",
                    name: host_id.to_string(),
                })
            })?;
        let _ = evict_cache_if_needed(library, &host, None);
        Ok(host)
    })
}

#[tauri::command(async)]
pub fn companion_pin_vibe(
    state: State<'_, AppState>,
    host_id: HostId,
    vibe_slug: String,
    pinned: bool,
) -> Result<Vec<String>, CommandError> {
    state.with_library(|library| {
        if pinned {
            library
                .companion_client()
                .pin_companion_vibe(&host_id, &vibe_slug)?;
        } else {
            let _ = library
                .companion_client()
                .unpin_companion_vibe(&host_id, &vibe_slug)?;
        }
        Ok(library
            .companion_client()
            .list_pinned_companion_vibes(&host_id)?
            .into_iter()
            .map(|p| p.vibe_slug)
            .collect())
    })
}

#[tauri::command]
pub async fn companion_download_pinned(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<CompanionDownloadSummary, CommandError> {
    let library_path = state.library_path().to_path_buf();
    let cache_dir = state.companion_cache_dir().to_path_buf();
    let (summary, maps) = tauri::async_runtime::spawn_blocking(move || {
        download_pinned(&library_path, &cache_dir, &host_id)
    })
    .await
    .map_err(|err| join_error(&err))??;
    state.note_changed_music_maps(maps);
    Ok(summary)
}

pub(super) fn download_pinned(
    library_path: &Path,
    cache_dir: &Path,
    host_id: &HostId,
) -> Result<(CompanionDownloadSummary, Vec<TrackId>), CommandError> {
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let host = paired_host(&library, host_id)?;
    let pending = pinned_tracks_to_download(&library, &host)
        .map_err(|err| CommandError::io(err.to_string()))?;
    let mut summary = CompanionDownloadSummary {
        downloaded: 0,
        failed: 0,
        cache_bytes: 0,
        error: None,
        maps_fetched: 0,
    };
    let mut unreachable = false;
    for (done, track_id) in pending.iter().enumerate() {
        match ensure_track_cached(&library, &host, *track_id, cache_dir) {
            Ok(_) => summary.downloaded += 1,
            Err(err) => {
                summary.error = Some(err.to_string());
                // Without the desktop every other track would fail too, each
                // after its own timeout.
                if matches!(err, CompanionError::Http(_) | CompanionError::Unauthorized) {
                    summary.failed += pending.len() - done;
                    unreachable = true;
                    break;
                }
                summary.failed += 1;
            }
        }
    }
    // Maps too, so Quick Double and the track view have the desktop's
    // sections and drops offline. Skipped once the desktop is unreachable.
    let maps = if unreachable {
        Vec::new()
    } else {
        fetch_pinned_music_maps(&library, host_id)
    };
    summary.maps_fetched = maps.len();
    summary.cache_bytes = library
        .companion_client()
        .companion_cache_total_bytes(host_id)
        .map_err(CoreError::from)?;
    Ok((summary, maps))
}

/// Fetches the desktop's map for every pinned track that lacks it, stopping
/// at the first network error. Returns the tracks whose map it replaced.
fn fetch_pinned_music_maps(library: &Library, host_id: &HostId) -> Vec<TrackId> {
    let mut stored = Vec::new();
    let pending = match library
        .companion_client()
        .pinned_tracks_needing_music_map(host_id)
    {
        Ok(pending) => pending,
        Err(err) => {
            log::warn!("Couldn't list pinned tracks needing maps: {err}");
            return stored;
        }
    };
    for track_id in pending {
        match overtone_companion::fetch_music_map(library, track_id, &DESKTOP_MAPS) {
            Ok(MapFetch::Stored) => stored.push(track_id),
            Ok(_) => {}
            Err(err @ (CompanionError::Http(_) | CompanionError::Unauthorized)) => {
                log::warn!("Stopped fetching track maps from the desktop: {err}");
                return stored;
            }
            Err(err) => {
                log::warn!(
                    "Couldn't fetch track {}'s map from the desktop: {err}",
                    track_id.0
                );
            }
        }
    }
    stored
}

/// The tracks among `track_ids` and any others whose stored map a paired
/// desktop's map replaced since the last call, so the frontend reloads maps
/// it already shows. First fetches the desktop's map for each of
/// `track_ids` the catalog newly lists, so a sync's new maps reach tracks
/// that are already open.
#[tauri::command]
pub async fn companion_changed_music_maps<R: Runtime>(
    app: AppHandle<R>,
    track_ids: Vec<TrackId>,
) -> Result<Vec<TrackId>, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        for track_id in track_ids {
            fetch_desktop_music_map(&state, track_id);
        }
        state.take_changed_music_maps()
    })
    .await
    .map_err(|err| join_error(&err))
}
