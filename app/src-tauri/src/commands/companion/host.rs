//! Desktop companion host HTTP server lifecycle commands.

#[cfg(desktop)]
use std::path::Path;

use overtone_companion::PairingPayload;
#[cfg(desktop)]
use overtone_core::CoreError;
use overtone_core::library::CompanionDevice;
#[cfg(desktop)]
use overtone_core::library::Library;
use overtone_core::model::{DeviceId, HostId};
use serde::{Deserialize, Serialize};
use tauri::State;
use ts_rs::TS;

#[cfg(desktop)]
use super::DEFAULT_COMPANION_PORT;
#[cfg(desktop)]
use crate::commands::join_error;
use crate::error::CommandError;
use crate::state::AppState;

/// Whether the host was running when the app last quit, so it starts again.
#[cfg(desktop)]
const HOST_ENABLED_SETTING_KEY: &str = "companion_host_enabled";
/// The port the host last used. Phones remember the address, so it is reused.
#[cfg(desktop)]
pub(super) const HOST_PORT_SETTING_KEY: &str = "companion_host_port";

/// Status of the desktop companion HTTP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionServerStatus {
    pub running: bool,
    pub port: Option<u16>,
    pub host_id: HostId,
    pub host_name: String,
    pub urls: Vec<String>,
    pub devices: Vec<CompanionDevice>,
    pub transcode_available: bool,
}

#[cfg(desktop)]
fn ensure_host_id(library: &Library) -> Result<HostId, CoreError> {
    Ok(overtone_companion::ensure_host_id(library)?)
}

#[cfg(desktop)]
fn default_host_name() -> String {
    overtone_companion::default_host_name("Overtone Desktop")
}

#[cfg(desktop)]
fn current_server_status(state: &AppState) -> Result<CompanionServerStatus, CommandError> {
    let (host_id, devices) = state.with_library(|library| {
        let host_id = ensure_host_id(library)?;
        let devices = library.companion_server().list_companion_devices()?;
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

#[cfg(mobile)]
fn mobile_server_unavailable() -> CommandError {
    CommandError::unavailable(
        "The companion host server runs on Overtone desktop; pair this phone with your Mac instead.",
    )
}

#[tauri::command]
pub async fn companion_server_status(
    state: State<'_, AppState>,
) -> Result<CompanionServerStatus, CommandError> {
    #[cfg(desktop)]
    {
        current_server_status(&state)
    }
    #[cfg(mobile)]
    {
        let _ = state;
        Err(mobile_server_unavailable())
    }
}

/// The file beside the library that remembers the highest catalog revision
/// phones were told (see `overtone_companion::epoch`). Named after the library
/// file, so libraries in one folder don't share it.
#[cfg(desktop)]
fn epoch_marker_path(library_path: &Path) -> std::path::PathBuf {
    let mut name = library_path
        .file_name()
        .map_or_else(|| "library".into(), std::ffi::OsStr::to_os_string);
    name.push(".catalog-epoch");
    library_path.with_file_name(name)
}

/// Starts the companion host unless it is running, and remembers to start it
/// with the app from now on.
#[cfg(desktop)]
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
#[cfg(desktop)]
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

#[cfg(desktop)]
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
    #[cfg(desktop)]
    {
        start_host(&state, port).await?;
        current_server_status(&state)
    }
    #[cfg(mobile)]
    {
        let _ = (state, port);
        Err(mobile_server_unavailable())
    }
}

#[tauri::command]
pub async fn companion_stop_server(
    state: State<'_, AppState>,
) -> Result<CompanionServerStatus, CommandError> {
    #[cfg(desktop)]
    {
        stop_host(&state)?;
        current_server_status(&state)
    }
    #[cfg(mobile)]
    {
        let _ = state;
        Err(mobile_server_unavailable())
    }
}

#[tauri::command]
pub async fn companion_create_pairing(
    state: State<'_, AppState>,
) -> Result<PairingPayload, CommandError> {
    #[cfg(desktop)]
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
    #[cfg(mobile)]
    {
        let _ = state;
        Err(mobile_server_unavailable())
    }
}

#[tauri::command(async)]
pub fn companion_revoke_device(
    state: State<'_, AppState>,
    device_id: DeviceId,
) -> Result<bool, CommandError> {
    state.with_library(|library| {
        Ok(library
            .companion_server()
            .revoke_companion_device(&device_id)?)
    })
}
