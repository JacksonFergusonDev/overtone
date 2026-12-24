//! Desktop-to-mobile companion sync commands (host server lifecycle on desktop
//! and pairing/sync/offline-pinning client on mobile).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use overtone_companion::{
    CompanionClient, CompanionError, CompanionOp, MapFetch, PairRequest, PairingPayload,
    SyncSummary, ensure_track_cached, evict_cache_if_needed, pinned_tracks_to_download,
    sync_with_host,
};
use overtone_core::library::{
    CompanionAudioQuality, CompanionDevice, CompanionHost, CompanionRejectedOp, Library,
    LibraryError, MapVersion,
};
use overtone_core::model::{AudioFormat, Track, TrackId, VibeId, VibePath};
use overtone_core::{CoreError, music_map};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime, State};
use ts_rs::TS;
use uuid::Uuid;

use super::join_error;
use crate::error::CommandError;
use crate::state::AppState;

/// Whether the host was running when the app last quit, so it starts again.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const HOST_ENABLED_SETTING_KEY: &str = "companion_host_enabled";
/// The port the host last used. Phones remember the address, so it is reused.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const HOST_PORT_SETTING_KEY: &str = "companion_host_port";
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

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn ensure_host_id(library: &Library) -> Result<String, CoreError> {
    Ok(overtone_companion::ensure_host_id(library)?)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn default_host_name() -> String {
    sysinfo::System::host_name()
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Overtone Desktop".to_string())
}

// Edits for paired hosts. Each of these is called in the `Library::transaction`
// that makes the edit, so that the edit and its place in the queue are one step.
// Apart, a catalog import that came in between would take the edit for an old
// value and undo it, and an edit that failed to be queued would never be sent.

fn enqueue(library: &Library, host_id: &str, op: &CompanionOp) -> Result<(), LibraryError> {
    let payload = serde_json::to_string(op).map_err(|err| LibraryError::Corrupt {
        column: "companion_outbox.payload",
        value: err.to_string(),
    })?;
    let op_id = Uuid::new_v4().to_string();
    library.enqueue_companion_op(&op_id, host_id, op.kind_str(), &payload)?;
    Ok(())
}

/// Records a global Vibe mutation (`VibeCreate`, `VibeRename`, `VibeDelete`)
/// into the outbox for every paired desktop host.
pub(crate) fn record_global_op(library: &Library, op: &CompanionOp) -> Result<(), LibraryError> {
    record_global_vibe_op(library, op, &HashMap::new())
}

/// The ID `host_id` has for the Vibe `vibe`, if it is known to have it.
fn remote_vibe_id(
    library: &Library,
    host_id: &str,
    vibe: VibeId,
) -> Result<Option<i64>, LibraryError> {
    Ok(library
        .companion_vibe_map(host_id)?
        .into_iter()
        .find_map(|(remote, local)| (local == vibe).then_some(remote)))
}

/// Each paired host's ID for the Vibe `vibe`, for the hosts that know it. Read
/// before the Vibe is deleted, because its mapping goes with it.
pub(crate) fn remote_vibe_ids(
    library: &Library,
    vibe: VibeId,
) -> Result<HashMap<String, i64>, LibraryError> {
    let mut ids = HashMap::new();
    for host in library.list_companion_hosts()? {
        if let Some(remote) = remote_vibe_id(library, &host.host_id, vibe)? {
            ids.insert(host.host_id, remote);
        }
    }
    Ok(ids)
}

/// [`record_global_op`] for an op that names a Vibe, with each host's ID for
/// it (see [`remote_vibe_ids`]). A host without an ID gets the slug alone.
pub(crate) fn record_global_vibe_op(
    library: &Library,
    op: &CompanionOp,
    remote_ids: &HashMap<String, i64>,
) -> Result<(), LibraryError> {
    // A mirror holds part of the server's library, so deleting a Vibe here says
    // nothing about the tracks in it that were never mirrored.
    let mirrored: BTreeSet<String> = match op {
        CompanionOp::VibeDelete { .. } => library
            .mirror_configs()?
            .into_iter()
            .map(|config| config.host_id)
            .collect(),
        _ => BTreeSet::new(),
    };
    for host in library.list_companion_hosts()? {
        if mirrored.contains(&host.host_id) {
            continue;
        }
        let op = op
            .clone()
            .with_vibe_id(remote_ids.get(&host.host_id).copied());
        enqueue(library, &host.host_id, &op)?;
    }
    Ok(())
}

/// Records a track-scoped mutation into the companion outbox if `track_id`
/// belongs to a paired desktop host.
pub(crate) fn record_track_op<F>(
    library: &Library,
    track_id: TrackId,
    build_op: F,
) -> Result<(), LibraryError>
where
    F: FnOnce(i64) -> CompanionOp,
{
    record_track_vibe_op(library, track_id, None, build_op)
}

/// The host a track belongs to and its ID there: a track on a paired desktop (a
/// phone's placeholder), or a track here that is a mirrored copy of a home
/// server's.
fn track_on_host(library: &Library, track: TrackId) -> Result<Option<(String, i64)>, LibraryError> {
    if let Some(ct) = library.companion_track_by_local_id(track)? {
        return Ok(Some((ct.host_id, ct.remote_track_id)));
    }
    Ok(library
        .mirror_link_for_track(track)?
        .map(|(host_id, link)| (host_id, link.remote_track_id)))
}

/// Queues the creation of `vibe` for each host of `tracks` that has not been
/// seen to have it, for example because it was made before pairing. Without
/// this the host would turn the assignment that follows down as "not found".
/// Creating a Vibe that exists changes nothing.
pub(crate) fn record_vibe_unknown_to_hosts(
    library: &Library,
    tracks: &[TrackId],
    vibe: VibeId,
    path: &VibePath,
) -> Result<(), LibraryError> {
    let mut hosts = BTreeSet::new();
    for track in tracks {
        hosts.extend(track_on_host(library, *track)?.map(|(host_id, _)| host_id));
    }
    let op = CompanionOp::VibeCreate {
        path: path.to_string(),
    };
    for host_id in hosts {
        if remote_vibe_id(library, &host_id, vibe)?.is_none() {
            enqueue(library, &host_id, &op)?;
        }
    }
    Ok(())
}

/// [`record_track_op`] for an op that names the Vibe `vibe`, which the host is
/// told by its own ID when it has one.
pub(crate) fn record_track_vibe_op<F>(
    library: &Library,
    track_id: TrackId,
    vibe: Option<VibeId>,
    build_op: F,
) -> Result<(), LibraryError>
where
    F: FnOnce(i64) -> CompanionOp,
{
    let Some((host_id, remote_track_id)) = track_on_host(library, track_id)? else {
        return Ok(());
    };
    let remote_vibe = match vibe {
        Some(vibe) => remote_vibe_id(library, &host_id, vibe)?,
        None => None,
    };
    let op = build_op(remote_track_id).with_vibe_id(remote_vibe);
    enqueue(library, &host_id, &op)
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

/// The original audio of a track from a paired desktop, for showing its
/// spectrum, or `None` for a track on this device. Refuses a compact copy of a
/// lossless file, whose spectrum would show the AAC encoder instead.
pub(crate) fn original_audio(
    library_path: &Path,
    cache_dir: &Path,
    track: &Track,
) -> Result<Option<std::path::PathBuf>, CommandError> {
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let Some(ct) = library
        .companion_track_by_local_id(track.id)
        .map_err(CoreError::from)?
    else {
        return Ok(None);
    };
    if track.quality.is_none() {
        return Err(CommandError::unavailable(
            "This track hasn't been analyzed yet. Audit it in Overtone on your Mac, then sync.",
        ));
    }
    let host = library
        .companion_host(&ct.host_id)
        .map_err(CoreError::from)?
        .ok_or_else(|| CommandError::internal("the track's paired desktop is gone"))?;
    let lossless = track
        .properties
        .format
        .is_some_and(AudioFormat::is_lossless);
    if lossless && host.audio_quality != CompanionAudioQuality::Original {
        return Err(CommandError::unavailable(
            "The spectrum needs the original file. Set Audio quality to Original in \
             Settings > Desktop companion.",
        ));
    }
    ensure_track_cached(&library, &host, track.id, cache_dir)
        .map(Some)
        .map_err(|err| CommandError::io(err.to_string()))
}

/// Cleans up a typed desktop address: `192.168.1.10` becomes
/// `http://192.168.1.10:4242`. An `https` address keeps its own default port.
pub(crate) fn normalize_address(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches('/');
    let (scheme, rest) = trimmed.split_once("://").unwrap_or(("http", trimmed));
    if scheme.eq_ignore_ascii_case("http") && !rest.contains(':') && !rest.contains('/') {
        format!("http://{rest}:{DEFAULT_COMPANION_PORT}")
    } else {
        format!("{scheme}://{rest}")
    }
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

/// The file beside the library that remembers the highest catalog revision
/// phones were told (see `overtone_companion::epoch`). Named after the library
/// file, so libraries in one folder don't share it.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn epoch_marker_path(library_path: &Path) -> std::path::PathBuf {
    let mut name = library_path
        .file_name()
        .map_or_else(|| "library".into(), std::ffi::OsStr::to_os_string);
    name.push(".catalog-epoch");
    library_path.with_file_name(name)
}

/// Starts the companion host unless it is running, and remembers to start it
/// with the app from now on.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) async fn start_host(state: &AppState, port: Option<u16>) -> Result<(), CommandError> {
    let lock_error = |_| CommandError::internal("companion server lock poisoned");
    if state
        .companion_server()
        .lock()
        .map_err(lock_error)?
        .is_some()
    {
        return Ok(());
    }

    // A phone paired with both would see every track twice, and its edits here
    // would not reach the server.
    if state.with_library(|library| Ok(!library.mirror_configs()?.is_empty()))? {
        return Err(CommandError::unavailable(
            "This Mac mirrors a home server, so it can't host for phones too. Pair your phone with the home server instead.",
        ));
    }

    let (host_id, saved_port) = state.with_library(|library| {
        Ok((
            ensure_host_id(library)?,
            library.setting::<u16>(HOST_PORT_SETTING_KEY)?,
        ))
    })?;
    let host_name = default_host_name();
    let desired_port = port.or(saved_port).unwrap_or(DEFAULT_COMPANION_PORT);

    // A library restored from a backup would hand out IDs again that phones
    // still hold. The marker remembers what phones were told, so this notices
    // a restore that left the marker behind. One that brought it back is
    // caught later, by a phone that saw more than the library has.
    let library_path = state.library_path().to_path_buf();
    let epoch_marker = epoch_marker_path(&library_path);
    let marker = epoch_marker.clone();
    let new_epoch = tauri::async_runtime::spawn_blocking(move || -> Result<bool, CommandError> {
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        let (_, new_epoch) = overtone_companion::epoch::check_on_start(&library, &marker)
            .map_err(|err| CommandError::io(err.to_string()))?;
        Ok(new_epoch)
    })
    .await
    .map_err(|err| join_error(&err))??;
    if new_epoch {
        log::warn!(
            "the library is older than, or not the one, the companion host last ran with (a restored backup?): \
             starting a new catalog epoch, so phones download the full catalog once"
        );
    }

    let config = |bind_port: u16| overtone_companion::CompanionServerConfig {
        library_path: state.library_path().to_path_buf(),
        host_id: host_id.clone(),
        host_name: host_name.clone(),
        transcode_cache_dir: state.companion_transcode_dir().to_path_buf(),
        transcode_cache_limit_bytes: overtone_companion::transcode::DEFAULT_CACHE_LIMIT_BYTES,
        bind_addr: std::net::SocketAddr::from(([0, 0, 0, 0], bind_port)),
        max_concurrent_transcodes: 2,
        epoch_marker: Some(epoch_marker.clone()),
    };

    let handle = match overtone_companion::start_server(config(desired_port)).await {
        Ok(handle) => handle,
        Err(_) if port.is_none() => overtone_companion::start_server(config(0))
            .await
            .map_err(|e| CommandError::io(e.to_string()))?,
        Err(e) => return Err(CommandError::io(e.to_string())),
    };
    let bound_port = handle.port();

    {
        let mut guard = state.companion_server().lock().map_err(lock_error)?;
        if guard.is_some() {
            // Another call started one in the meantime.
            handle.shutdown();
            return Ok(());
        }
        *guard = Some(handle);
    }
    state.with_library(|library| {
        library.set_setting(HOST_ENABLED_SETTING_KEY, &true)?;
        library.set_setting(HOST_PORT_SETTING_KEY, &bound_port)?;
        Ok(())
    })
}

/// Starts the companion host at launch if it was running when the app quit.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) async fn resume_host(state: &AppState) {
    let enabled = state.with_library(|library| {
        Ok(library
            .setting::<bool>(HOST_ENABLED_SETTING_KEY)?
            .unwrap_or(false))
    });
    if matches!(enabled, Ok(true))
        && let Err(err) = start_host(state, None).await
    {
        log::warn!("couldn't start the companion host: {}", err.message);
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) fn stop_host(state: &AppState) -> Result<(), CommandError> {
    if let Ok(mut guard) = state.companion_server().lock()
        && let Some(handle) = guard.take()
    {
        handle.shutdown();
    }
    state.with_library(|library| Ok(library.set_setting(HOST_ENABLED_SETTING_KEY, &false)?))
}

#[tauri::command]
pub async fn companion_start_server(
    state: State<'_, AppState>,
    port: Option<u16>,
) -> Result<CompanionServerStatus, CommandError> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        start_host(&state, port).await?;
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
        stop_host(&state)?;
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
        start_host(&state, None).await?;
        // It writes to the library, which can mean waiting for another writer:
        // not while holding the lock, and not on a thread other commands need.
        let pairing = state
            .companion_server()
            .lock()
            .map_err(|_| CommandError::internal("companion server lock poisoned"))?
            .as_ref()
            .ok_or_else(|| CommandError::internal("companion server not running"))?
            .pairing();
        tauri::async_runtime::spawn_blocking(move || pairing.start())
            .await
            .map_err(|err| join_error(&err))?
            .map_err(|err| CommandError::internal(err.to_string()))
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
            let rejected_ops = library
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

/// Removes one turned-down edit from the list.
#[tauri::command(async)]
pub fn companion_dismiss_rejected_op(
    state: State<'_, AppState>,
    id: i64,
) -> Result<bool, CommandError> {
    state.with_library(|library| Ok(library.delete_rejected_companion_op(id)?))
}

#[tauri::command]
pub async fn companion_pair(
    state: State<'_, AppState>,
    base_urls: Vec<String>,
    code: String,
    device_name: String,
    host_id: Option<String>,
) -> Result<SyncSummary, CommandError> {
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        pair(
            &library_path,
            &base_urls,
            &code,
            &device_name,
            host_id.as_deref(),
        )
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Pairs at the first address that works. With `host_id`, only that desktop
/// will do, and the phone's earlier pairing with it is replaced.
fn pair(
    library_path: &Path,
    addresses: &[String],
    code: &str,
    device_name: &str,
    host_id: Option<&str>,
) -> Result<SyncSummary, CommandError> {
    let mut library = Library::open(library_path).map_err(CoreError::from)?;
    let previous = match host_id {
        Some(id) => library.companion_host(id).map_err(CoreError::from)?,
        None => None,
    };
    let base_urls: Vec<String> = addresses.iter().map(|a| normalize_address(a)).collect();
    let (base_url, pair_resp) = CompanionClient::pair_at_any(
        &base_urls,
        &PairRequest {
            code: code.trim().to_string(),
            device_name: device_name.to_string(),
            host_id: host_id.map(str::to_string),
            previous_token: previous.map(|host| host.token),
        },
    )
    .map_err(|err| CommandError::io(err.to_string()))?;
    let host = library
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
    host_id: String,
    base_url: String,
) -> Result<CompanionHost, CommandError> {
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || set_address(&library_path, &host_id, &base_url))
        .await
        .map_err(|err| join_error(&err))?
}

fn set_address(
    library_path: &Path,
    host_id: &str,
    address: &str,
) -> Result<CompanionHost, CommandError> {
    let base_url = normalize_address(address);
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let host = paired_host(&library, host_id)?;
    let found = CompanionClient::new(&base_url, &host.token)
        .health()
        .map_err(|err| CommandError::io(err.to_string()))?;
    if found.host_id != host_id {
        return Err(CommandError::io(format!(
            "{base_url} is {}, not {}",
            found.host_name, host.name
        )));
    }
    library
        .update_companion_host_address(host_id, &base_url)
        .map_err(CoreError::from)?;
    paired_host(&library, host_id)
}

fn paired_host(library: &Library, host_id: &str) -> Result<CompanionHost, CommandError> {
    library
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

/// When each desktop last couldn't be reached for a map.
static UNREACHABLE: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());

/// Fetches the paired desktop's map for `track_id` when the catalog lists one
/// this phone hasn't fetched, so a track mapped by Music Understanding on the
/// Mac gets the Mac's sections and drops. Blocks on the network; call it off
/// the main thread. Does nothing for a local track. A failure is logged and
/// leaves the phone's own map in use.
pub(crate) fn fetch_desktop_music_map(state: &AppState, track_id: TrackId) {
    let due = state.with_library(|library| {
        Ok(library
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
    let paused = UNREACHABLE
        .lock()
        .ok()
        .and_then(|hosts| hosts.get(&host_id).copied())
        .is_some_and(|since| since.elapsed() < UNREACHABLE_PAUSE);
    if paused {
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
            if let Ok(mut hosts) = UNREACHABLE.lock() {
                hosts.insert(host_id, Instant::now());
            }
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
pub fn companion_unpair(state: State<'_, AppState>, host_id: String) -> Result<bool, CommandError> {
    unpair(&state, &host_id)
}

/// Forgets a desktop and deletes the audio kept from it. The desktop chose
/// `host_id`, so it only names a folder if it is a plain name; an ID stored
/// before pairing checked that is still forgotten.
fn unpair(state: &AppState, host_id: &str) -> Result<bool, CommandError> {
    let deleted = state.with_library(|library| Ok(library.delete_companion_host(host_id)?))?;
    if deleted && overtone_companion::is_plain_host_id(host_id) {
        let _ = std::fs::remove_dir_all(state.companion_cache_dir().join(host_id));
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
        let host = paired_host(&library, &host_id)?;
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
        let _ = evict_cache_if_needed(library, &host, None);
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
    let (summary, maps) = tauri::async_runtime::spawn_blocking(move || {
        download_pinned(&library_path, &cache_dir, &host_id)
    })
    .await
    .map_err(|err| join_error(&err))??;
    state.note_changed_music_maps(maps);
    Ok(summary)
}

fn download_pinned(
    library_path: &Path,
    cache_dir: &Path,
    host_id: &str,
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
        .companion_cache_total_bytes(host_id)
        .map_err(CoreError::from)?;
    Ok((summary, maps))
}

/// Fetches the desktop's map for every pinned track that lacks it, stopping
/// at the first network error. Returns the tracks whose map it replaced.
fn fetch_pinned_music_maps(library: &Library, host_id: &str) -> Vec<TrackId> {
    let mut stored = Vec::new();
    let pending = match library.pinned_tracks_needing_music_map(host_id) {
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

#[cfg(test)]
mod tests {
    use overtone_core::library::ScannedTrack;
    use overtone_core::model::{
        AudioProperties, EmbeddedKeyBpm, MetadataField, NewSuggestion, TrackTags,
    };
    use tauri::async_runtime::block_on;
    use tempfile::TempDir;

    use super::*;

    fn app(dir: &TempDir, name: &str) -> AppState {
        AppState::open(
            Some(&dir.path().join(name).join("library.sqlite")),
            dir.path().join(name).join("cache").join("spectrograms"),
        )
    }

    /// A desktop with one track in the `Peak` Vibe, hosting on a free port.
    fn desktop(dir: &TempDir) -> AppState {
        let state = app(dir, "desktop");
        let file = dir.path().join("a.flac");
        std::fs::write(&file, b"audio").expect("write");
        state
            .with_library(|library| {
                let (track, _) = library.upsert_scanned(&ScannedTrack {
                    path: file.to_string_lossy().into_owned(),
                    file_size: 5,
                    modified_at: 1,
                    audio_hash: Some("a".into()),
                    properties: AudioProperties {
                        format: Some(AudioFormat::Flac),
                        ..AudioProperties::default()
                    },
                    tags: TrackTags::default(),
                    embedded: EmbeddedKeyBpm::default(),
                })?;
                let vibe = library.create_vibe(&VibePath::parse("Peak").expect("path"))?;
                library.assign_vibe(&[track], vibe.id)?;
                Ok(())
            })
            .expect("seed");
        block_on(start_host(&state, Some(0))).expect("start");
        state
    }

    fn port(state: &AppState) -> u16 {
        let guard = state.companion_server().lock().expect("lock");
        guard.as_ref().expect("running").port()
    }

    /// A phone paired with `desktop`, and the desktop's ID.
    fn paired_phone(dir: &TempDir, desktop: &AppState) -> (AppState, String) {
        let phone = app(dir, "phone");
        let code = {
            let guard = desktop.companion_server().lock().expect("lock");
            guard
                .as_ref()
                .expect("running")
                .create_pairing()
                .expect("pairing")
                .code
        };
        let address = format!("127.0.0.1:{}", port(desktop));
        let summary = pair(
            phone.library_path(),
            std::slice::from_ref(&address),
            &code,
            "Phone",
            None,
        )
        .expect("pair");
        assert_eq!(summary.import.tracks_imported, 1);
        (phone, summary.host_id)
    }

    fn only_track(state: &AppState) -> Track {
        let mut tracks = state
            .with_library(|library| Ok(library.tracks()?))
            .expect("tracks");
        assert_eq!(tracks.len(), 1);
        tracks.remove(0)
    }

    #[test]
    fn addresses_are_completed() {
        for (typed, full) in [
            (" 192.168.1.10 ", "http://192.168.1.10:4242"),
            ("192.168.1.10:5000", "http://192.168.1.10:5000"),
            ("http://mac.local/", "http://mac.local:4242"),
            ("http://mac.local:4242/", "http://mac.local:4242"),
            ("https://mac.example.ts.net", "https://mac.example.ts.net"),
        ] {
            assert_eq!(normalize_address(typed), full);
        }
    }

    #[test]
    fn the_host_resumes_on_the_same_port_unless_it_was_stopped() {
        let dir = TempDir::new().expect("tempdir");
        let first = desktop(&dir);
        let used = port(&first);
        // Quitting drops the state without calling `stop_host`.
        let handle = first.companion_server().lock().expect("lock").take();
        handle.expect("running").shutdown();
        drop(first);

        let second = app(&dir, "desktop");
        block_on(resume_host(&second));
        // The old listener may take a moment to close; the host still runs.
        assert!(second.companion_server().lock().expect("lock").is_some());
        let saved = second
            .with_library(|library| Ok(library.setting::<u16>(HOST_PORT_SETTING_KEY)?))
            .expect("setting");
        assert_eq!(saved, Some(port(&second)));
        assert_ne!(used, 0);

        stop_host(&second).expect("stop");
        drop(second);
        let third = app(&dir, "desktop");
        block_on(resume_host(&third));
        assert!(third.companion_server().lock().expect("lock").is_none());
    }

    fn catalog_epoch(state: &AppState) -> String {
        state
            .with_library(|library| Ok(library.companion_catalog_epoch()?))
            .expect("epoch")
    }

    /// Quits the app the way the test above does, leaving the host's files.
    fn quit(state: AppState) {
        let handle = state.companion_server().lock().expect("lock").take();
        handle.expect("running").shutdown();
    }

    #[test]
    fn a_restored_library_starts_a_new_catalog_epoch() {
        let dir = TempDir::new().expect("tempdir");
        let first = desktop(&dir);
        let library_file = first.library_path().to_path_buf();
        let backup = dir.path().join("backup.sqlite");
        first
            .with_library(|library| Ok(library.backup_to(&backup)?))
            .expect("backup");

        // The library moves on and a phone is told about it.
        first
            .with_library(|library| {
                library.create_vibe(&VibePath::parse("Dubs").expect("path"))?;
                library.create_vibe(&VibePath::parse("Rollers").expect("path"))?;
                Ok(())
            })
            .expect("vibes");
        let (_phone, _) = paired_phone(&dir, &first);
        let marker = library_file.with_file_name("library.sqlite.catalog-epoch");
        assert!(marker.is_file(), "the marker is beside the library");
        let epoch = catalog_epoch(&first);
        quit(first);

        // An ordinary restart keeps the epoch.
        let second = app(&dir, "desktop");
        block_on(start_host(&second, Some(0))).expect("restart");
        assert_eq!(catalog_epoch(&second), epoch);
        quit(second);

        // Someone puts the older library back, and the app starts. The backup
        // is of the same library, so it has the same epoch, and a revision
        // from before the one the phone was told.
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(
                library_file.with_file_name(format!("library.sqlite{suffix}")),
            );
        }
        std::fs::copy(&backup, &library_file).expect("restore");
        let third = app(&dir, "desktop");
        assert_eq!(catalog_epoch(&third), epoch);
        block_on(start_host(&third, Some(0))).expect("start after the restore");
        assert_ne!(catalog_epoch(&third), epoch, "a new epoch");
        quit(third);
    }

    #[test]
    fn an_accepted_suggestion_is_queued_for_the_desktop() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let track = only_track(&phone).id;
        let suggestion = phone
            .with_library(|library| {
                library.add_suggestions(
                    track,
                    &[NewSuggestion {
                        field: MetadataField::Year,
                        value: "2015".into(),
                        provider: "test".into(),
                        provider_ref: None,
                        confidence: None,
                    }],
                )?;
                Ok(library.suggestions(Some(track), None)?[0].id)
            })
            .expect("suggest");
        crate::commands::metadata::accept(&phone, suggestion, true).expect("accept");

        let mut library = Library::open(phone.library_path()).expect("open");
        let host = paired_host(&library, &host_id).expect("host");
        assert_eq!(
            sync_with_host(&mut library, &host)
                .expect("sync")
                .ops_pushed,
            1
        );
        for (state, id) in [(&phone, track), (&desktop, only_track(&desktop).id)] {
            let year = state
                .with_library(|library| Ok(library.field_value(id, MetadataField::Year)?))
                .expect("field");
            assert_eq!(year.value.as_deref(), Some("2015"));
        }
    }

    #[test]
    fn an_edit_that_cannot_be_queued_is_not_made() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, _) = paired_phone(&dir, &desktop);
        let track = only_track(&phone).id;
        let vibe = crate::commands::vibes::create(&phone, "Dubs")
            .expect("vibe")
            .id;
        let before = only_track(&phone);
        let names = || -> Vec<String> {
            crate::commands::vibes::vibes(&phone)
                .expect("vibes")
                .iter()
                .map(|vibe| vibe.path.to_string())
                .collect()
        };
        let names_before = names();
        rusqlite::Connection::open(phone.library_path())
            .expect("open")
            .execute_batch(
                "CREATE TRIGGER no_queue BEFORE INSERT ON companion_outbox BEGIN
                     SELECT RAISE(ABORT, 'disk full');
                 END;",
            )
            .expect("trigger");
        crate::commands::vibes::assign(&phone, &[track], vibe).expect_err("assign");
        crate::commands::quality::mark_review(
            &phone,
            track,
            overtone_core::model::ReviewStatus::VerifiedOk,
        )
        .expect_err("review");
        crate::commands::vibes::rename(&phone, vibe, "Rollers").expect_err("rename");
        crate::commands::vibes::delete(&phone, vibe).expect_err("delete");
        crate::commands::vibes::create(&phone, "Other").expect_err("create");
        assert_eq!(only_track(&phone).vibes, before.vibes);
        assert_eq!(only_track(&phone).quality, before.quality);
        assert_eq!(names(), names_before);
    }

    #[test]
    fn a_vibe_the_desktop_does_not_have_is_created_there_when_it_is_used() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        // The phone had a Vibe of its own before it was paired.
        let vibe = crate::commands::vibes::create(&app(&dir, "phone"), "Warmup/Deep")
            .expect("vibe")
            .id;
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let track = only_track(&phone).id;
        crate::commands::vibes::assign(&phone, &[track], vibe).expect("assign");

        let mut library = Library::open(phone.library_path()).expect("open");
        let host = paired_host(&library, &host_id).expect("host");
        let summary = sync_with_host(&mut library, &host).expect("sync");
        assert_eq!((summary.ops_pushed, summary.ops_skipped), (2, 0));
        let on_desktop = only_track(&desktop);
        let made = desktop
            .with_library(|library| {
                let path = VibePath::parse("Warmup/Deep").expect("path");
                Ok(library.vibe_by_path(&path)?.expect("created").id)
            })
            .expect("vibe");
        assert!(on_desktop.vibes.contains(&made));
        assert!(only_track(&phone).vibes.contains(&vibe));
    }

    #[test]
    fn a_new_address_must_answer_as_the_paired_desktop() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let path = phone.library_path();
        let before = paired_host(&Library::open(path).expect("open"), &host_id).expect("host");

        set_address(path, &host_id, "127.0.0.1:1").expect_err("nothing there");
        let same = paired_host(&Library::open(path).expect("open"), &host_id).expect("host");
        assert_eq!(same, before);

        let address = format!("localhost:{}", port(&desktop));
        let moved = set_address(path, &host_id, &address).expect("move");
        assert_eq!(moved.base_url, format!("http://{address}"));
    }

    #[test]
    fn unpairing_deletes_only_that_desktops_downloads() {
        let dir = TempDir::new().expect("tempdir");
        let phone = app(&dir, "phone");
        let elsewhere = dir.path().join("elsewhere");
        let cache = phone.companion_cache_dir().to_path_buf();
        let kept = [elsewhere.join("song"), cache.join("other-mac").join("song")];
        for file in &kept {
            std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
            std::fs::write(file, b"audio").expect("write");
        }
        let absolute = elsewhere.to_string_lossy().into_owned();
        for host_id in ["..", ".", "", absolute.as_str()] {
            phone
                .with_library(|library| {
                    Ok(library.upsert_companion_host(host_id, "Mac", "http://127.0.0.1:9", "t")?)
                })
                .expect("host");
            assert!(unpair(&phone, host_id).expect("unpair"), "{host_id:?}");
            assert!(phone.library_path().is_file(), "{host_id:?}");
            assert!(kept.iter().all(|file| file.is_file()), "{host_id:?}");
        }
        assert!(!unpair(&phone, "other-mac").expect("not paired"));
        assert!(kept[1].is_file());

        phone
            .with_library(|library| {
                Ok(library.upsert_companion_host("other-mac", "Mac", "http://127.0.0.1:9", "t")?)
            })
            .expect("host");
        assert!(unpair(&phone, "other-mac").expect("unpair"));
        assert!(!cache.join("other-mac").exists());
    }

    #[test]
    fn a_waveform_that_cannot_be_fetched_is_an_error_not_a_missing_one() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let id = only_track(&phone).id;
        let peaks = || crate::commands::quality::waveform_peaks(&phone, id);
        assert!(peaks().expect("the desktop has none").is_none());
        phone
            .with_library(|library| {
                Ok(library.update_companion_host_address(&host_id, "http://127.0.0.1:1")?)
            })
            .expect("address");
        assert_eq!(peaks().expect_err("unreachable").code, "io");
    }

    #[test]
    fn pinned_downloads_live_beside_the_library_and_report_failures() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        assert_eq!(
            phone.companion_cache_dir(),
            dir.path().join("phone").join("companion-cache")
        );
        phone
            .with_library(|library| Ok(library.pin_companion_vibe(&host_id, "peak")?))
            .expect("pin");
        let download = || {
            download_pinned(phone.library_path(), phone.companion_cache_dir(), &host_id)
                .map(|(summary, _)| summary)
        };

        let done = download().expect("download");
        assert_eq!((done.downloaded, done.failed, done.error), (1, 0, None));

        std::fs::remove_dir_all(phone.companion_cache_dir()).expect("clear");
        std::fs::remove_file(dir.path().join("a.flac")).expect("delete source");
        let failed = download().expect("download");
        assert_eq!((failed.downloaded, failed.failed), (0, 1));
        assert!(failed.error.is_some());
    }

    fn map(bpm: f32) -> overtone_core::model::MusicMap {
        overtone_core::model::MusicMap {
            duration_sec: 180.0,
            bpm: Some(bpm),
            beats: vec![0.5, 1.0],
            bars: vec![0.5],
            sections: Vec::new(),
            segment_starts: Vec::new(),
            phrase_starts: Vec::new(),
            curve_start_sec: 0.0,
            curve_interval_sec: 0.05,
            instruments: Vec::new(),
            loudness: Vec::new(),
            integrated_lufs: None,
        }
    }

    fn save_map(state: &AppState, version: MapVersion<'_>, bpm: f32) {
        let track = only_track(state);
        state
            .with_library(|library| {
                music_map::save_with_version(
                    library,
                    track.id,
                    version,
                    Some((&map(bpm), "27A1")),
                    track.audio_hash.as_deref(),
                )
            })
            .expect("save map");
    }

    fn stored_map(state: &AppState) -> Option<(String, Option<f32>)> {
        let track = only_track(state);
        state
            .with_library(|library| {
                let stored = library.music_map(track.id)?;
                let map = music_map::load_any(library, track.id, track.audio_hash.as_deref())?;
                Ok(stored.zip(map).map(|(s, m)| (s.algorithm, m.bpm)))
            })
            .expect("map")
    }

    fn sync(phone: &AppState, host_id: &str) {
        let mut library = Library::open(phone.library_path()).expect("open");
        let host = paired_host(&library, host_id).expect("host");
        sync_with_host(&mut library, &host).expect("sync");
    }

    #[test]
    fn the_phone_takes_the_desktops_track_map_over_its_own() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let track = only_track(&phone);

        // Nothing to fetch before the desktop maps the track.
        fetch_desktop_music_map(&phone, track.id);
        assert_eq!(stored_map(&phone), None);

        // The phone mapped it itself, then the Mac's Music Understanding did.
        save_map(&phone, music_map::LOCAL_MAP_VERSION, 87.0);
        save_map(&desktop, music_map::MAP_VERSION, 174.0);
        sync(&phone, &host_id);
        fetch_desktop_music_map(&phone, track.id);
        assert_eq!(
            stored_map(&phone),
            Some((music_map::ALGORITHM.to_owned(), Some(174.0)))
        );
        // The frontend learns the map changed, so it reloads one it shows.
        assert_eq!(phone.take_changed_music_maps(), vec![track.id]);
        assert!(phone.take_changed_music_maps().is_empty());
        // Opening the track or loading it in Quick Double reads it from here.
        let loaded = phone
            .with_library(|library| music_map::load(library, track.id, track.audio_hash.as_deref()))
            .expect("load");
        assert_eq!(loaded.and_then(|m| m.bpm), Some(174.0));

        // A weaker map from the desktop doesn't replace it.
        save_map(&desktop, music_map::LOCAL_MAP_VERSION, 87.0);
        sync(&phone, &host_id);
        fetch_desktop_music_map(&phone, track.id);
        assert_eq!(
            stored_map(&phone),
            Some((music_map::ALGORITHM.to_owned(), Some(174.0)))
        );
        assert!(phone.take_changed_music_maps().is_empty());
        let fetched = phone
            .with_library(|library| Ok(library.companion_track_by_local_id(track.id)?))
            .expect("track")
            .expect("companion");
        assert_eq!(fetched.music_map_fetched_at, fetched.remote_music_map_at);
    }

    #[test]
    fn pinned_downloads_bring_the_desktops_track_maps() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        save_map(&desktop, music_map::MAP_VERSION, 174.0);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        phone
            .with_library(|library| Ok(library.pin_companion_vibe(&host_id, "peak")?))
            .expect("pin");
        let (summary, maps) =
            download_pinned(phone.library_path(), phone.companion_cache_dir(), &host_id)
                .expect("download");
        assert_eq!(summary.maps_fetched, 1);
        assert_eq!(maps, vec![only_track(&phone).id]);
        assert_eq!(
            stored_map(&phone),
            Some((music_map::ALGORITHM.to_owned(), Some(174.0)))
        );
    }

    #[test]
    fn the_spectrum_is_never_drawn_from_a_compact_copy() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let mut track = only_track(&phone);
        let original = |track: &Track| {
            original_audio(phone.library_path(), phone.companion_cache_dir(), track)
        };
        assert_eq!(
            original(&track).expect_err("not analyzed").code,
            "unavailable"
        );

        track.quality = Some(overtone_core::model::QualityReport {
            verdict: overtone_core::model::QualityVerdict::Pass,
            cutoff_hz: None,
            confidence: None,
            reason: None,
            analyzer_version: 1,
            analyzed_at: 1,
            review: overtone_core::model::ReviewStatus::Unreviewed,
            reviewed_at: None,
            spectral_verdict: None,
            spectral_confidence: None,
            model: None,
        });
        let path = original(&track).expect("original").expect("companion");
        assert_eq!(std::fs::read(path).expect("read"), b"audio");

        phone
            .with_library(|library| {
                Ok(library.update_companion_host_prefs(
                    &host_id,
                    CompanionAudioQuality::Aac256,
                    4096,
                )?)
            })
            .expect("prefs");
        assert_eq!(original(&track).expect_err("compact").code, "unavailable");
    }

    #[cfg(desktop)]
    #[test]
    fn a_mac_that_mirrors_a_server_does_not_host_for_phones() {
        use crate::commands::mirror;
        let dir = TempDir::new().expect("tempdir");
        let server = desktop(&dir);
        let code = || {
            let guard = server.companion_server().lock().expect("lock");
            let running = guard.as_ref().expect("running");
            running.create_pairing().expect("pairing").code
        };
        let mac = app(&dir, "mac");
        block_on(start_host(&mac, Some(0))).expect("hosting");
        let root = dir.path().join("Mirror");
        let pair = |code: String| {
            block_on(mirror::pair(
                &mac,
                vec![format!("127.0.0.1:{}", port(&server))],
                code,
                "Mac mirror".to_owned(),
                root.to_string_lossy().into_owned(),
            ))
        };

        // A folder that can't be used is refused before the code is spent.
        let code = code();
        pair(code.clone()).expect_err("no such folder");
        assert!(mac.companion_server().lock().expect("lock").is_some());
        std::fs::create_dir(&root).expect("mkdir");
        let host_id = pair(code).expect("pair").host.host_id;

        assert!(mac.companion_server().lock().expect("lock").is_none());
        let refused = block_on(start_host(&mac, Some(0))).expect_err("one role at a time");
        assert_eq!(refused.code, "unavailable");
        block_on(resume_host(&mac));
        assert!(mac.companion_server().lock().expect("lock").is_none());

        mirror::unlink(&mac, &host_id).expect("unlink");
        block_on(start_host(&mac, Some(0))).expect("hosting again");
    }

    #[cfg(desktop)]
    #[test]
    fn a_vibe_edit_on_a_mirror_reaches_the_server_but_deleting_one_does_not() {
        use crate::commands::vibes;
        use overtone_core::library::{MirrorConfig, MirrorState};
        let dir = TempDir::new().expect("tempdir");
        let mac = app(&dir, "mac");
        let track = mac
            .with_library(|library| {
                library.upsert_companion_host("pi", "Pi", "http://pi:4242", "token")?;
                library.set_mirror_config(&MirrorConfig {
                    host_id: "pi".to_owned(),
                    root: "/m".to_owned(),
                    all_tracks: true,
                    vibe_slugs: Vec::new(),
                    vibe_ids: std::collections::BTreeMap::new(),
                })?;
                let (track, _) = library.upsert_scanned(&ScannedTrack {
                    path: "/m/a.flac".to_owned(),
                    file_size: 1,
                    modified_at: 1,
                    audio_hash: Some("a".to_owned()),
                    properties: AudioProperties::default(),
                    tags: TrackTags::default(),
                    embedded: EmbeddedKeyBpm::default(),
                })?;
                library.link_mirror_track("pi", track, 42, Some("a"), MirrorState::Linked)?;
                library.create_vibe(&VibePath::parse("Mine").expect("path"))?;
                Ok(track)
            })
            .expect("seed");
        let vibe = vibes::vibes(&mac).expect("vibes")[0].id;
        vibes::assign(&mac, &[track], vibe).expect("assign");
        vibes::delete(&mac, vibe).expect("delete");
        let queued: Vec<String> = mac
            .with_library(|library| Ok(library.list_companion_outbox("pi")?))
            .expect("outbox")
            .into_iter()
            .map(|entry| entry.kind)
            .collect();
        assert_eq!(queued, ["vibe_create", "vibe_assign"]);
    }

    #[cfg(desktop)]
    #[test]
    fn an_edit_to_a_mirrored_track_is_queued_for_its_server() {
        use overtone_core::library::MirrorState;
        let library = Library::open_in_memory().expect("library");
        library
            .upsert_companion_host("pi", "Pi", "http://pi:4242", "token")
            .expect("host");
        let scanned = |path: &str, hash: &str| ScannedTrack {
            path: path.to_owned(),
            file_size: 1,
            modified_at: 1,
            audio_hash: Some(hash.to_owned()),
            properties: AudioProperties::default(),
            tags: TrackTags::default(),
            embedded: EmbeddedKeyBpm::default(),
        };
        let mut library = library;
        let (mirrored, _) = library
            .upsert_scanned(&scanned("/m/a.flac", "a"))
            .expect("a");
        let (other, _) = library
            .upsert_scanned(&scanned("/m/b.flac", "b"))
            .expect("b");
        library
            .link_mirror_track("pi", mirrored, 42, Some("a"), MirrorState::Linked)
            .expect("link");
        let review = |remote_track_id| CompanionOp::SetReview {
            remote_track_id,
            review: overtone_core::model::ReviewStatus::VerifiedOk,
        };

        record_track_op(&library, mirrored, review).expect("queue");
        record_track_op(&library, other, review).expect("nothing to queue");

        let queued = library.list_companion_outbox("pi").expect("outbox");
        assert_eq!(queued.len(), 1, "only the mirrored track's edit is sent");
        assert!(queued[0].payload.contains("\"remote_track_id\":42"));
    }

    /// What a reconnect must leave alone: the mirror's configuration, its
    /// links, the edits waiting to be sent, and the tracks in the library.
    #[cfg(desktop)]
    type Kept = (
        overtone_core::library::MirrorConfig,
        Vec<overtone_core::library::MirrorLink>,
        Vec<String>,
        usize,
    );

    #[cfg(desktop)]
    fn kept(mac: &AppState, host_id: &str) -> Kept {
        mac.with_library(|library| {
            Ok((
                library.mirror_config(host_id)?.expect("config"),
                library.mirror_links(host_id)?,
                library
                    .list_companion_outbox(host_id)?
                    .into_iter()
                    .map(|entry| entry.op_id)
                    .collect(),
                library.tracks()?.len(),
            ))
        })
        .expect("kept")
    }

    /// A Mac that mirrors `server`, with a Vibe chosen, a track linked, and an
    /// edit waiting to be sent.
    #[cfg(desktop)]
    fn mirroring(dir: &TempDir, server: &AppState) -> (AppState, String) {
        use crate::commands::mirror;
        use overtone_core::library::MirrorState;
        let mac = app(dir, "mac");
        let root = dir.path().join("Mirror");
        std::fs::create_dir(&root).expect("mkdir");
        let code = {
            let guard = server.companion_server().lock().expect("lock");
            guard
                .as_ref()
                .expect("running")
                .create_pairing()
                .expect("pairing")
                .code
        };
        let host_id = block_on(mirror::pair(
            &mac,
            vec![format!("127.0.0.1:{}", port(server))],
            code,
            "Mac mirror".to_owned(),
            root.to_string_lossy().into_owned(),
        ))
        .expect("pair")
        .host
        .host_id;
        mac.with_library(|library| {
            library.set_mirror_vibes(
                &host_id,
                &["peak".to_owned()],
                &[("peak".to_owned(), 3)].into_iter().collect(),
            )?;
            let (track, _) = library.upsert_scanned(&ScannedTrack {
                path: root.join("a.flac").to_string_lossy().into_owned(),
                file_size: 1,
                modified_at: 1,
                audio_hash: Some("a".to_owned()),
                properties: AudioProperties::default(),
                tags: TrackTags::default(),
                embedded: EmbeddedKeyBpm::default(),
            })?;
            library.link_mirror_track(&host_id, track, 42, Some("a"), MirrorState::Linked)?;
            library.enqueue_companion_op("op-1", &host_id, "set_review", "{}")?;
            Ok(())
        })
        .expect("seed");
        (mac, host_id)
    }

    #[cfg(desktop)]
    fn reconnect_mirror(
        mac: &AppState,
        host_id: &str,
        address: &str,
        code: Option<&str>,
    ) -> Result<overtone_core::library::CompanionHost, CommandError> {
        block_on(crate::commands::mirror::reconnect(
            mac,
            host_id.to_owned(),
            vec![address.to_owned()],
            code.map(str::to_owned),
        ))
        .map(|status| status.host)
    }

    #[cfg(desktop)]
    #[test]
    fn a_mirror_follows_its_server_to_a_new_address_and_keeps_everything() {
        let dir = TempDir::new().expect("tempdir");
        let server = desktop(&dir);
        let (mac, host_id) = mirroring(&dir, &server);
        let before = kept(&mac, &host_id);
        let token = |mac: &AppState| {
            mac.with_library(|library| Ok(library.companion_host(&host_id)?.expect("host")))
                .expect("host")
        };
        let old = token(&mac);

        // Nothing answers there: the address stays as it was.
        reconnect_mirror(&mac, &host_id, "127.0.0.1:1", None).expect_err("nothing there");
        assert_eq!(token(&mac), old);

        let address = format!("localhost:{}", port(&server));
        let moved = reconnect_mirror(&mac, &host_id, &address, None).expect("reconnect");
        assert_eq!(moved.base_url, format!("http://{address}"));
        assert_eq!(moved.token, old.token, "no new pairing without a code");
        assert_eq!(kept(&mac, &host_id), before);
    }

    #[cfg(desktop)]
    #[test]
    fn a_mirror_whose_pairing_was_revoked_pairs_again_with_a_new_code() {
        let dir = TempDir::new().expect("tempdir");
        let server = desktop(&dir);
        let (mac, host_id) = mirroring(&dir, &server);
        let before = kept(&mac, &host_id);
        let old = mac
            .with_library(|library| Ok(library.companion_host(&host_id)?.expect("host")))
            .expect("host");
        // The server's operator revokes this Mac.
        server
            .with_library(|library| {
                for device in library.list_companion_devices()? {
                    library.revoke_companion_device(&device.device_id)?;
                }
                Ok(())
            })
            .expect("revoke");
        assert!(matches!(
            CompanionClient::new(&old.base_url, &old.token).health(),
            Err(CompanionError::Unauthorized)
        ));

        let code = {
            let guard = server.companion_server().lock().expect("lock");
            guard
                .as_ref()
                .expect("running")
                .create_pairing()
                .expect("pairing")
                .code
        };
        let address = format!("127.0.0.1:{}", port(&server));
        let host = reconnect_mirror(&mac, &host_id, &address, Some(&code)).expect("pair again");
        assert_ne!(host.token, old.token);
        CompanionClient::new(&host.base_url, &host.token)
            .health()
            .expect("the new token works");
        // Nothing was imported, and the setup is as it was.
        assert_eq!(kept(&mac, &host_id), before);
        let placeholders = mac
            .with_library(|library| Ok(library.companion_track_by_remote_id(&host_id, 1)?))
            .expect("query");
        assert!(placeholders.is_none(), "no placeholder track was made");
    }

    #[cfg(desktop)]
    #[test]
    fn a_mirror_will_not_reconnect_to_another_server_or_during_a_pass() {
        let dir = TempDir::new().expect("tempdir");
        let server = desktop(&dir);
        let (mac, host_id) = mirroring(&dir, &server);
        let before = kept(&mac, &host_id);
        let host_before = mac
            .with_library(|library| Ok(library.companion_host(&host_id)?.expect("host")))
            .expect("host");

        // Another server, with its own code, that must not receive this one's.
        let other_dir = TempDir::new().expect("tempdir");
        let other = desktop(&other_dir);
        let other_address = format!("127.0.0.1:{}", port(&other));
        let other_code = {
            let guard = other.companion_server().lock().expect("lock");
            guard
                .as_ref()
                .expect("running")
                .create_pairing()
                .expect("pairing")
                .code
        };
        for code in [None, Some(other_code.as_str())] {
            let refused =
                reconnect_mirror(&mac, &host_id, &other_address, code).expect_err("another server");
            assert!(refused.message.contains("another"), "{}", refused.message);
        }
        let unchanged = mac
            .with_library(|library| Ok(library.companion_host(&host_id)?.expect("host")))
            .expect("host");
        assert_eq!(unchanged, host_before);
        assert_eq!(kept(&mac, &host_id), before);
        // Its code was never sent, so it still works.
        let paired =
            CompanionClient::pair(&format!("http://{other_address}"), &other_code, "Check")
                .expect("unspent");
        assert!(!paired.token.is_empty());

        // While a pass runs, the server must not change under it.
        let address = format!("localhost:{}", port(&server));
        let pass = mac.begin_mirror().expect("a pass");
        let busy = reconnect_mirror(&mac, &host_id, &address, None).expect_err("busy");
        assert_eq!(busy.code, "busy");
        drop(pass);
        reconnect_mirror(&mac, &host_id, &address, None).expect("after the pass");
    }

    #[cfg(desktop)]
    #[test]
    fn choosing_a_vibe_for_a_mirror_keeps_the_server_ids_of_the_others_and_unchoosing_drops_its_own()
     {
        let dir = TempDir::new().expect("tempdir");
        let server = desktop(&dir);
        let (mac, host_id) = mirroring(&dir, &server);
        let root = kept(&mac, &host_id).0.root;
        let set = |slugs: &[&str]| {
            crate::commands::mirror::set_scope(
                &mac,
                host_id.clone(),
                root.clone(),
                false,
                slugs.iter().map(ToString::to_string).collect(),
            )
            .expect("scope")
            .config
        };
        // `peak` is chosen, and its server ID (3) is known.
        let more = set(&["peak", "rollers"]);
        assert_eq!(more.vibe_ids.get("peak"), Some(&3));
        assert_eq!(more.vibe_ids.get("rollers"), None, "not known yet");
        let fewer = set(&["rollers"]);
        assert!(fewer.vibe_ids.is_empty(), "its ID went with it");
        assert_eq!(kept(&mac, &host_id).0, fewer, "saved");
    }
}
