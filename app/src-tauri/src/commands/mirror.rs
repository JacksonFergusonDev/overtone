//! Mirror mode: this Mac keeps real copies of a home server's tracks in a
//! folder, so DJ software can point at them. See
//! `engineering/decisions/home-server-mirror.md`.
//!
//! Nothing here deletes, replaces, or moves an audio file. The mirror folder
//! only gains files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use overtone_companion::mirror::{
    MirrorPlan, MirrorProgress, MirrorRunContext, ServerMirrorReport, check_mirror_folder,
    disk_free_space, fetch_and_plan, plan_fits, prepare_pass, run_mirror,
};
use overtone_companion::{CompanionClient, CompanionError, PairRequest};
use overtone_core::CoreError;
use overtone_core::fs::ProtectedRoots;
use overtone_core::library::{
    CompanionHost, CompanionRejectedOp, Library, MirrorConfig, MirrorLink, MirrorState,
};
use overtone_core::model::{HostId, TrackId};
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
    host_id: &HostId,
) -> Result<(CompanionHost, MirrorConfig), CommandError> {
    let host = library
        .companion_client()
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
        .companion_client()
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
            .companion_client()
            .companion_outbox_count(&config.host_id)
            .map_err(CoreError::from)?,
        rejected_ops: library
            .companion_client()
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
            .companion_client()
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
    host_id: HostId,
    root: String,
    all_tracks: bool,
    vibe_slugs: Vec<String>,
) -> Result<MirrorStatus, CommandError> {
    set_scope(&state, host_id, root, all_tracks, vibe_slugs)
}

pub(crate) fn set_scope(
    state: &AppState,
    host_id: HostId,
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
    host_id: HostId,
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
    host_id: HostId,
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
        let progress_cb = |progress: &MirrorProgress| {
            let _ = on_progress.send(progress.clone());
        };
        let cancel_flag = guard.cancel_flag();
        let ctx = MirrorRunContext {
            lib: &library,
            client: &client,
            catalog: &catalog,
            config: &config,
            roots: ProtectedRoots::global(),
            free_space: &disk_free_space,
            on_progress: &progress_cb,
            cancel: &cancel_flag,
        };
        let report = run_mirror(&ctx, &plan, &mut ingest).map_err(|err| server_error(&err))?;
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
    host_id: HostId,
    base_urls: Vec<String>,
    code: Option<String>,
) -> Result<MirrorStatus, CommandError> {
    reconnect(&state, host_id, base_urls, code).await
}

pub(crate) async fn reconnect(
    state: &AppState,
    host_id: HostId,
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
    host_id: &HostId,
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
                .companion_client()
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
                    host_id: Some(host_id.clone()),
                    previous_token: Some(host.token.clone()),
                },
            )
            .map_err(|err| CommandError::io(err.to_string()))?;
            library
                .companion_client()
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
pub fn mirror_unlink(state: State<'_, AppState>, host_id: HostId) -> Result<(), CommandError> {
    unlink(&state, &host_id)
}

pub(crate) fn unlink(state: &AppState, host_id: &HostId) -> Result<(), CommandError> {
    let library = open(state)?;
    library
        .remove_mirror_config(host_id)
        .map_err(CoreError::from)?;
    library
        .companion_client()
        .delete_companion_host(host_id)
        .map_err(CoreError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use overtone_core::library::ScannedTrack;
    use overtone_core::model::{
        AudioProperties, CompanionOpKind, EmbeddedKeyBpm, ErrorCode, OpId, RemoteTrackId,
        RemoteVibeId, Secret, TrackTags, VibePath,
    };
    use tauri::async_runtime::block_on;
    use tempfile::TempDir;

    use super::*;
    use crate::commands::companion::tests::{app, desktop, port};
    use crate::commands::companion::{resume_host, start_host};

    #[test]
    fn a_mac_that_mirrors_a_server_does_not_host_for_phones() {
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
        let pair_mac = |code: String| {
            block_on(pair(
                &mac,
                vec![format!("127.0.0.1:{}", port(&server))],
                code,
                "Mac mirror".to_owned(),
                root.to_string_lossy().into_owned(),
            ))
        };

        // A folder that can't be used is refused before the code is spent.
        let code = code();
        pair_mac(code.clone()).expect_err("no such folder");
        assert!(mac.companion_server().lock().expect("lock").is_some());
        std::fs::create_dir(&root).expect("mkdir");
        let host_id = pair_mac(code).expect("pair").host.host_id;

        assert!(mac.companion_server().lock().expect("lock").is_none());
        let refused = block_on(start_host(&mac, Some(0))).expect_err("one role at a time");
        assert_eq!(refused.code, ErrorCode::Unavailable);
        block_on(resume_host(&mac));
        assert!(mac.companion_server().lock().expect("lock").is_none());

        unlink(&mac, &host_id).expect("unlink");
        block_on(start_host(&mac, Some(0))).expect("hosting again");
    }

    #[test]
    fn a_vibe_edit_on_a_mirror_reaches_the_server_but_deleting_one_does_not() {
        use crate::commands::vibes;
        let dir = TempDir::new().expect("tempdir");
        let mac = app(&dir, "mac");
        let track = mac
            .with_library(|library| {
                library.companion_client().upsert_companion_host(
                    &HostId::new("pi"),
                    "Pi",
                    "http://pi:4242",
                    &Secret::new("token"),
                )?;
                library.set_mirror_config(&MirrorConfig {
                    host_id: HostId::new("pi"),
                    root: "/m".to_owned(),
                    all_tracks: true,
                    vibe_slugs: Vec::new(),
                    vibe_ids: BTreeMap::new(),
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
                library.link_mirror_track(
                    &HostId::new("pi"),
                    track,
                    RemoteTrackId(42),
                    Some("a"),
                    MirrorState::Linked,
                )?;
                library.create_vibe(&VibePath::parse("Mine").expect("path"))?;
                Ok(track)
            })
            .expect("seed");
        let vibe = vibes::vibes(&mac).expect("vibes")[0].id;
        vibes::assign(&mac, &[track], vibe).expect("assign");
        vibes::delete(&mac, vibe).expect("delete");
        let queued: Vec<_> = mac
            .with_library(|library| {
                Ok(library
                    .companion_client()
                    .list_companion_outbox(&HostId::new("pi"))?)
            })
            .expect("outbox")
            .into_iter()
            .map(|entry| entry.kind)
            .collect();
        assert_eq!(
            queued,
            [CompanionOpKind::VibeCreate, CompanionOpKind::VibeAssign].map(Into::into)
        );
    }

    #[test]
    fn an_edit_to_a_mirrored_track_is_queued_for_its_server() {
        let library = Library::open_in_memory().expect("library");
        library
            .companion_client()
            .upsert_companion_host(
                &HostId::new("pi"),
                "Pi",
                "http://pi:4242",
                &Secret::new("token"),
            )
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
        let (mirrored, _) = library
            .upsert_scanned(&scanned("/m/a.flac", "a"))
            .expect("a");
        let (other, _) = library
            .upsert_scanned(&scanned("/m/b.flac", "b"))
            .expect("b");
        library
            .link_mirror_track(
                &HostId::new("pi"),
                mirrored,
                RemoteTrackId(42),
                Some("a"),
                MirrorState::Linked,
            )
            .expect("link");
        let review = |remote_track_id| overtone_companion::CompanionOp::SetReview {
            remote_track_id,
            review: overtone_core::model::ReviewStatus::VerifiedOk,
        };

        overtone_companion::outbox::record_track_op(&library, mirrored, review).expect("queue");
        overtone_companion::outbox::record_track_op(&library, other, review)
            .expect("nothing to queue");

        let queued = library
            .companion_client()
            .list_companion_outbox(&HostId::new("pi"))
            .expect("outbox");
        assert_eq!(queued.len(), 1, "only the mirrored track's edit is sent");
        assert!(queued[0].payload.contains("\"remote_track_id\":42"));
    }

    /// What a reconnect must leave alone: the mirror's configuration, its
    /// links, the edits waiting to be sent, and the tracks in the library.
    type Kept = (MirrorConfig, Vec<MirrorLink>, Vec<OpId>, usize);

    fn kept(mac: &AppState, host_id: &HostId) -> Kept {
        mac.with_library(|library| {
            Ok((
                library.mirror_config(host_id)?.expect("config"),
                library.mirror_links(host_id)?,
                library
                    .companion_client()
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
    fn mirroring(dir: &TempDir, server: &AppState) -> (AppState, HostId) {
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
        let host_id = block_on(pair(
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
                &[("peak".to_owned(), RemoteVibeId(3))].into_iter().collect(),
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
            library.link_mirror_track(
                &host_id,
                track,
                RemoteTrackId(42),
                Some("a"),
                MirrorState::Linked,
            )?;
            library.companion_client().enqueue_companion_op(
                &OpId::new("op-1"),
                &host_id,
                CompanionOpKind::SetReview,
                Some(RemoteTrackId(42)),
                "{}",
            )?;
            Ok(())
        })
        .expect("seed");
        (mac, host_id)
    }

    fn reconnect_mirror(
        mac: &AppState,
        host_id: &HostId,
        address: &str,
        code: Option<&str>,
    ) -> Result<CompanionHost, CommandError> {
        block_on(reconnect(
            mac,
            host_id.clone(),
            vec![address.to_owned()],
            code.map(str::to_owned),
        ))
        .map(|status| status.host)
    }

    #[test]
    fn a_mirror_follows_its_server_to_a_new_address_and_keeps_everything() {
        let dir = TempDir::new().expect("tempdir");
        let server = desktop(&dir);
        let (mac, host_id) = mirroring(&dir, &server);
        let before = kept(&mac, &host_id);
        let token = |mac: &AppState| {
            mac.with_library(|library| {
                Ok(library
                    .companion_client()
                    .companion_host(&host_id)?
                    .expect("host"))
            })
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

    #[test]
    fn a_mirror_whose_pairing_was_revoked_pairs_again_with_a_new_code() {
        let dir = TempDir::new().expect("tempdir");
        let server = desktop(&dir);
        let (mac, host_id) = mirroring(&dir, &server);
        let before = kept(&mac, &host_id);
        let old = mac
            .with_library(|library| {
                Ok(library
                    .companion_client()
                    .companion_host(&host_id)?
                    .expect("host"))
            })
            .expect("host");
        // The server's operator revokes this Mac.
        server
            .with_library(|library| {
                for device in library.companion_server().list_companion_devices()? {
                    library
                        .companion_server()
                        .revoke_companion_device(&device.device_id)?;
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
            .with_library(|library| {
                Ok(library
                    .companion_client()
                    .companion_track_by_remote_id(&host_id, RemoteTrackId(1))?)
            })
            .expect("query");
        assert!(placeholders.is_none(), "no placeholder track was made");
    }

    #[test]
    fn a_mirror_will_not_reconnect_to_another_server_or_during_a_pass() {
        let dir = TempDir::new().expect("tempdir");
        let server = desktop(&dir);
        let (mac, host_id) = mirroring(&dir, &server);
        let before = kept(&mac, &host_id);
        let host_before = mac
            .with_library(|library| {
                Ok(library
                    .companion_client()
                    .companion_host(&host_id)?
                    .expect("host"))
            })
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
            .with_library(|library| {
                Ok(library
                    .companion_client()
                    .companion_host(&host_id)?
                    .expect("host"))
            })
            .expect("host");
        assert_eq!(unchanged, host_before);
        assert_eq!(kept(&mac, &host_id), before);
        // Its code was never sent, so it still works.
        let paired =
            CompanionClient::pair(&format!("http://{other_address}"), &other_code, "Check")
                .expect("unspent");
        assert!(!paired.token.expose().is_empty());

        // While a pass runs, the server must not change under it.
        let address = format!("localhost:{}", port(&server));
        let pass = mac.begin_mirror().expect("a pass");
        let busy = reconnect_mirror(&mac, &host_id, &address, None).expect_err("busy");
        assert_eq!(busy.code, ErrorCode::Busy);
        drop(pass);
        reconnect_mirror(&mac, &host_id, &address, None).expect("after the pass");
    }

    #[test]
    fn choosing_a_vibe_for_a_mirror_keeps_the_server_ids_of_the_others_and_unchoosing_drops_its_own()
     {
        let dir = TempDir::new().expect("tempdir");
        let server = desktop(&dir);
        let (mac, host_id) = mirroring(&dir, &server);
        let root = kept(&mac, &host_id).0.root;
        let set = |slugs: &[&str]| {
            set_scope(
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
        assert_eq!(more.vibe_ids.get("peak"), Some(&RemoteVibeId(3)));
        assert_eq!(more.vibe_ids.get("rollers"), None, "not known yet");
        let fewer = set(&["rollers"]);
        assert!(fewer.vibe_ids.is_empty(), "its ID went with it");
        assert_eq!(kept(&mac, &host_id).0, fewer, "saved");
    }
}
