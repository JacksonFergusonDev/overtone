//! Mirror mode: this Mac keeps real copies of a home server's tracks in a
//! folder, so DJ software can point at them. See
//! `engineering/decisions/home-server-mirror.md`.
//!
//! Nothing here deletes, replaces, or moves an audio file. The mirror folder
//! only gains files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use overtone_companion::mirror::{
    MirrorPlan, MirrorProgress, ServerMirrorReport, check_mirror_folder, disk_free_space,
    fetch_and_plan, plan_fits, prepare_pass, run_mirror,
};
use overtone_companion::{CompanionClient, CompanionError, PairRequest};
use overtone_core::CoreError;
use overtone_core::fs::ProtectedRoots;
use overtone_core::library::{
    CompanionHost, CompanionRejectedOp, Library, MirrorConfig, MirrorLink, MirrorState,
};
use overtone_core::model::TrackId;
use serde::{Deserialize, Serialize};
use tauri::State;
use tauri::ipc::Channel;
use ts_rs::TS;

use super::companion::normalize_address;
use super::join_error;
use crate::error::CommandError;
use crate::state::AppState;

/// The name the server lists this Mac under, as the setup form gives it.
const DEVICE_NAME: &str = "Mac mirror";

/// What a failed request to the server means for the user. A token the server
/// has revoked is the one failure with a way out.
fn server_error(err: &CompanionError) -> CommandError {
    match err {
        CompanionError::Unauthorized => CommandError::io(
            "The server no longer accepts this Mac, so its pairing was probably revoked. Use Reconnect with a new pairing code.",
        ),
        other => CommandError::io(other.to_string()),
    }
}

/// A mirrored track the user should know about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorTrackRef {
    pub track_id: TrackId,
    pub path: String,
}

/// One server this Mac mirrors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorStatus {
    pub host: CompanionHost,
    pub config: MirrorConfig,
    /// Tracks whose file is the server's current track.
    pub linked: u64,
    /// Files whose audio the server has since replaced. They stay here.
    pub superseded: Vec<MirrorTrackRef>,
    /// Files the server no longer has. They stay here.
    pub gone: Vec<MirrorTrackRef>,
    /// Edits made here that wait for the next pass.
    pub pending_ops: u64,
    /// Edits the server turned down in the last 30 days, newest first.
    pub rejected_ops: Vec<CompanionRejectedOp>,
}

/// A Vibe on the server, to choose from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorVibe {
    pub slug: String,
    pub path: String,
}

/// What a pass would do, and whether it fits on the disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorPreview {
    pub plan: MirrorPlan,
    pub download_bytes: u64,
    /// Free bytes where the files go, if the system said.
    pub free_bytes: Option<u64>,
    /// Whether the downloads fit, with the space a pass leaves free.
    pub fits: bool,
    /// The server's Vibes, for choosing what to mirror.
    pub server_vibes: Vec<MirrorVibe>,
}

fn open(state: &AppState) -> Result<Library, CommandError> {
    Ok(Library::open(state.library_path()).map_err(CoreError::from)?)
}

fn host_and_config(
    library: &Library,
    host_id: &str,
) -> Result<(CompanionHost, MirrorConfig), CommandError> {
    let host = library
        .companion_host(host_id)
        .map_err(CoreError::from)?
        .ok_or_else(|| CommandError::io(format!("server '{host_id}' is not paired")))?;
    let config = library
        .mirror_config(host_id)
        .map_err(CoreError::from)?
        .ok_or_else(|| CommandError::io(format!("'{host_id}' is not set up for mirroring")))?;
    Ok((host, config))
}

fn status_for(library: &Library, config: MirrorConfig) -> Result<MirrorStatus, CommandError> {
    let host = library
        .companion_host(&config.host_id)
        .map_err(CoreError::from)?
        .ok_or_else(|| CommandError::io("the server is no longer paired"))?;
    let links = library
        .mirror_links(&config.host_id)
        .map_err(CoreError::from)?;
    let refs = |state: MirrorState| -> Result<Vec<MirrorTrackRef>, CommandError> {
        links
            .iter()
            .filter(|link: &&MirrorLink| link.state == state)
            .map(|link| {
                Ok(MirrorTrackRef {
                    track_id: link.track_id,
                    path: library.track(link.track_id).map_err(CoreError::from)?.path,
                })
            })
            .collect()
    };
    let linked = links
        .iter()
        .filter(|l| l.state == MirrorState::Linked)
        .count() as u64;
    Ok(MirrorStatus {
        host,
        linked,
        superseded: refs(MirrorState::Superseded)?,
        gone: refs(MirrorState::Gone)?,
        pending_ops: library
            .companion_outbox_count(&config.host_id)
            .map_err(CoreError::from)?,
        rejected_ops: library
            .list_rejected_companion_ops()
            .map_err(CoreError::from)?
            .into_iter()
            .filter(|op| op.host_id == config.host_id)
            .collect(),
        config,
    })
}

/// Every server this Mac mirrors.
#[tauri::command(async)]
pub fn mirror_status(state: State<'_, AppState>) -> Result<Vec<MirrorStatus>, CommandError> {
    let library = open(&state)?;
    library
        .mirror_configs()
        .map_err(CoreError::from)?
        .into_iter()
        .map(|config| status_for(&library, config))
        .collect()
}

/// Pairs with a home server for mirroring. Unlike a phone, the Mac does not
/// import the server's tracks as placeholders: they come later as real files.
#[tauri::command]
pub async fn mirror_pair(
    state: State<'_, AppState>,
    base_urls: Vec<String>,
    code: String,
    device_name: String,
    root: String,
) -> Result<MirrorStatus, CommandError> {
    pair(&state, base_urls, code, device_name, root).await
}

pub(crate) async fn pair(
    state: &AppState,
    base_urls: Vec<String>,
    code: String,
    device_name: String,
    root: String,
) -> Result<MirrorStatus, CommandError> {
    let library_path = state.library_path().to_path_buf();
    let status = tauri::async_runtime::spawn_blocking(move || {
        // Checked first, because the code works once.
        check_folder(&root)?;
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        let addresses: Vec<String> = base_urls.iter().map(|a| normalize_address(a)).collect();
        let (base_url, paired) = CompanionClient::pair_at_any(
            &addresses,
            &PairRequest {
                code: code.trim().to_owned(),
                device_name,
                host_id: None,
                previous_token: None,
            },
        )
        .map_err(|err| CommandError::io(err.to_string()))?;
        library
            .upsert_companion_host(&paired.host_id, &paired.host_name, &base_url, &paired.token)
            .map_err(CoreError::from)?;
        let config = MirrorConfig {
            host_id: paired.host_id,
            root,
            all_tracks: false,
            vibe_slugs: Vec::new(),
            vibe_ids: BTreeMap::new(),
        };
        library
            .set_mirror_config(&config)
            .map_err(CoreError::from)?;
        status_for(&library, config)
    })
    .await
    .map_err(|err| join_error(&err))??;
    // One role at a time: phones pair with the server from now on.
    super::companion::stop_host(state)?;
    Ok(status)
}

fn check_folder(root: &str) -> Result<(), CommandError> {
    check_mirror_folder(ProtectedRoots::global(), Path::new(root))
        .map(drop)
        .map_err(|err| CommandError::io(err.to_string()))
}

/// Chooses what to mirror and where it goes.
#[tauri::command(async)]
pub fn mirror_set_scope(
    state: State<'_, AppState>,
    host_id: String,
    root: String,
    all_tracks: bool,
    vibe_slugs: Vec<String>,
) -> Result<MirrorStatus, CommandError> {
    set_scope(&state, host_id, root, all_tracks, vibe_slugs)
}

pub(crate) fn set_scope(
    state: &AppState,
    host_id: String,
    root: String,
    all_tracks: bool,
    vibe_slugs: Vec<String>,
) -> Result<MirrorStatus, CommandError> {
    let library = open(state)?;
    let (_, before) = host_and_config(&library, &host_id)?;
    if before.root != root {
        check_folder(&root)?;
    }
    // The server's IDs for Vibes that stay chosen are kept, so a rename on the
    // server is still followed. Taking one out takes its ID out too.
    let vibe_ids = before
        .vibe_ids
        .into_iter()
        .filter(|(slug, _)| vibe_slugs.contains(slug))
        .collect();
    let config = MirrorConfig {
        host_id,
        root,
        all_tracks,
        vibe_slugs,
        vibe_ids,
    };
    library
        .set_mirror_config(&config)
        .map_err(CoreError::from)?;
    status_for(&library, config)
}

fn client_for(host: &CompanionHost) -> CompanionClient {
    CompanionClient::new(&host.base_url, &host.token)
}

/// What a pass would do, without downloading anything.
#[tauri::command]
pub async fn mirror_preview(
    state: State<'_, AppState>,
    host_id: String,
) -> Result<MirrorPreview, CommandError> {
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        let (host, config) = host_and_config(&library, &host_id)?;
        let (catalog, config, plan) = fetch_and_plan(&library, &client_for(&host), &config)
            .map_err(|err| server_error(&err))?;
        let root = Path::new(&config.root);
        let free_bytes = disk_free_space(root);
        Ok(MirrorPreview {
            fits: plan_fits(&plan, root, free_bytes),
            server_vibes: catalog
                .vibes
                .iter()
                .map(|v| MirrorVibe {
                    slug: v.slug.clone(),
                    path: v.path.clone(),
                })
                .collect(),
            download_bytes: plan.download_bytes(),
            free_bytes,
            plan,
        })
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Sends the edits made here to the server, then downloads and links what the
/// plan says. Reports progress per file.
#[tauri::command]
pub async fn mirror_run(
    state: State<'_, AppState>,
    host_id: String,
    on_progress: Channel<MirrorProgress>,
) -> Result<ServerMirrorReport, CommandError> {
    let guard = state
        .begin_mirror()
        .ok_or_else(|| CommandError::busy("A mirror pass is already running."))?;
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = guard;
        let library = Library::open(&library_path).map_err(CoreError::from)?;
        let (host, config) = host_and_config(&library, &host_id)?;
        let client = client_for(&host);
        // Edits made here go first, so the server's catalog already has them,
        // and a Vibe renamed here is followed.
        let pass =
            prepare_pass(&library, &host, &client, &config).map_err(|err| server_error(&err))?;
        let (catalog, config, plan) = (pass.catalog, pass.config, pass.plan);
        let ingest_path: PathBuf = library_path.clone();
        let mut ingest = move |file: &Path| -> Result<TrackId, overtone_companion::CompanionError> {
            let mut lib = Library::open(&ingest_path)?;
            overtone_core::scan::import_paths(&mut lib, &[file.to_path_buf()]).map_err(|err| {
                overtone_companion::CompanionError::Mirror(format!(
                    "scanning {}: {err}",
                    file.display()
                ))
            })?;
            lib.track_by_path(&file.to_string_lossy())?
                .map(|track| track.id)
                .ok_or_else(|| {
                    overtone_companion::CompanionError::Mirror(format!(
                        "{} was not added to the library",
                        file.display()
                    ))
                })
        };
        let report = run_mirror(
            &library,
            &client,
            &catalog,
            &config,
            &plan,
            ProtectedRoots::global(),
            &disk_free_space,
            &mut ingest,
            &|progress| {
                let _ = on_progress.send(progress.clone());
            },
            &guard.cancel_flag(),
        )
        .map_err(|err| server_error(&err))?;
        Ok(ServerMirrorReport {
            edits_sent: pass.edits_sent,
            edits_rejected: pass.edits_rejected,
            ..report
        })
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Points a mirror at its server again, with everything else kept: the folder,
/// the choice of Vibes, the links, and the edits that wait to be sent. Without a
/// `code` it is the server's new address, and the server at it must be this one.
/// With one it is also a new pairing, for a server that was reset or a Mac whose
/// pairing was revoked. Unlike setting up, it imports nothing.
#[tauri::command]
pub async fn mirror_reconnect(
    state: State<'_, AppState>,
    host_id: String,
    base_urls: Vec<String>,
    code: Option<String>,
) -> Result<MirrorStatus, CommandError> {
    reconnect(&state, host_id, base_urls, code).await
}

pub(crate) async fn reconnect(
    state: &AppState,
    host_id: String,
    base_urls: Vec<String>,
    code: Option<String>,
) -> Result<MirrorStatus, CommandError> {
    // A pass in the middle of a download must not find its server changed.
    let guard = state.begin_mirror().ok_or_else(|| {
        CommandError::busy(
            "A mirror pass is running. Wait for it to finish or stop it, then reconnect.",
        )
    })?;
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        reconnect_to(&library_path, &host_id, &base_urls, code.as_deref())
    })
    .await
    .map_err(|err| join_error(&err))?
}

fn reconnect_to(
    library_path: &Path,
    host_id: &str,
    base_urls: &[String],
    code: Option<&str>,
) -> Result<MirrorStatus, CommandError> {
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let (host, config) = host_and_config(&library, host_id)?;
    let addresses: Vec<String> = base_urls
        .iter()
        .map(|a| a.trim())
        .filter(|a| !a.is_empty())
        .map(normalize_address)
        .collect();
    if addresses.is_empty() {
        return Err(CommandError::io("Enter the server's address."));
    }
    match code.map(str::trim).filter(|code| !code.is_empty()) {
        None => {
            let address = address_of_server(&addresses, &host)?;
            library
                .update_companion_host_address(host_id, &address)
                .map_err(CoreError::from)?;
        }
        Some(code) => {
            // Only the server meant gets the code and the old token.
            let (base_url, paired) = CompanionClient::pair_at_any(
                &addresses,
                &PairRequest {
                    code: code.to_owned(),
                    device_name: DEVICE_NAME.to_owned(),
                    host_id: Some(host_id.to_owned()),
                    previous_token: Some(host.token.clone()),
                },
            )
            .map_err(|err| CommandError::io(err.to_string()))?;
            library
                .upsert_companion_host(&paired.host_id, &paired.host_name, &base_url, &paired.token)
                .map_err(CoreError::from)?;
        }
    }
    status_for(&library, config)
}

/// The first of `addresses` where this server answers. Each is asked who it is
/// before anything else is sent, because an address can have been given to
/// another device.
fn address_of_server(addresses: &[String], host: &CompanionHost) -> Result<String, CommandError> {
    let mut failure = None;
    for address in addresses {
        match CompanionClient::host_id_at(address) {
            Ok(found) if found == host.host_id => return Ok(address.clone()),
            // Another server says more than an address that does not answer.
            Ok(_) => {
                failure = Some(format!("{address} is another server, not {}.", host.name));
            }
            Err(err) => {
                failure.get_or_insert_with(|| format!("Couldn't reach {address}: {err}"));
            }
        }
    }
    Err(CommandError::io(failure.unwrap_or_default()))
}

/// Stops the running pass after the file it is on.
#[tauri::command(async)]
pub fn mirror_cancel(state: State<'_, AppState>) {
    state.cancel_mirror();
}

/// Stops mirroring and forgets the server. Every file and every track stays.
#[tauri::command(async)]
pub fn mirror_unlink(state: State<'_, AppState>, host_id: String) -> Result<(), CommandError> {
    unlink(&state, &host_id)
}

pub(crate) fn unlink(state: &AppState, host_id: &str) -> Result<(), CommandError> {
    let library = open(state)?;
    library
        .remove_mirror_config(host_id)
        .map_err(CoreError::from)?;
    library
        .delete_companion_host(host_id)
        .map_err(CoreError::from)?;
    Ok(())
}
