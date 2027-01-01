//! Execution of a mirror pass: downloading, verifying, linking, and Vibe mapping.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use overtone_fs::ProtectedRoots;
use overtone_library::{Library, MirrorConfig, MirrorState};
use overtone_model::{HostId, RemoteTrackId, TrackId, VibeId, VibePath};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::fs::{
    FreeSpace, already_placed, bytes_needed, check_mirror_folder, free_name, has_room, hash_of,
    part_of, plan_fits,
};
use super::plan::{MirrorPlan, PlannedDownload};
use crate::CompanionError;
use crate::client::CompanionClient;
use crate::protocol::{CatalogResponse, CatalogTrack};

/// Where a pass is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorProgress {
    pub done: u64,
    pub total: u64,
    pub file_name: String,
}

/// A track that could not be mirrored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ServerMirrorFailure {
    pub remote_track_id: RemoteTrackId,
    pub file_name: String,
    pub reason: String,
}

/// What a pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ServerMirrorReport {
    pub linked: u64,
    /// Tracks the server moved, which kept their files and were linked to the
    /// server's new track.
    pub moved: u64,
    pub downloaded: u64,
    pub superseded: u64,
    pub gone: u64,
    pub failed: Vec<ServerMirrorFailure>,
    /// The disk is too full: nothing was downloaded, or, if something else
    /// filled it meanwhile, the pass stopped before the next file.
    pub out_of_space: bool,
    pub cancelled: bool,
    /// Why the pass ended before it was done, when going on was pointless: the
    /// server turned this Mac away or stopped answering, or the folder is gone.
    /// What finished before stays.
    pub stopped: Option<String>,
    /// Chosen Vibes the server does not have, so nothing was mirrored for them.
    pub missing_vibes: Vec<String>,
    pub bytes_downloaded: u64,
    /// Edits made here that the server took.
    pub edits_sent: u64,
    /// Edits made here that the server turned down (listed in the status).
    pub edits_rejected: u64,
}

/// Shared dependencies and callbacks for [`run_mirror`].
pub struct MirrorRunContext<'a> {
    pub lib: &'a Library,
    pub client: &'a CompanionClient,
    pub catalog: &'a CatalogResponse,
    pub config: &'a MirrorConfig,
    pub roots: &'a ProtectedRoots,
    pub free_space: FreeSpace<'a>,
    pub on_progress: &'a dyn Fn(&MirrorProgress),
    pub cancel: &'a AtomicBool,
}

/// Does what `plan` says. `ingest` adds a finished file to the library and
/// returns its track (the desktop app scans it with `overtone-core`).
///
/// Server Vibes are added to a track when it is first linked, and never taken
/// away. Edits made later on the server do not flow back here yet.
pub fn run_mirror(
    ctx: &MirrorRunContext<'_>,
    plan: &MirrorPlan,
    ingest: &mut dyn FnMut(&Path) -> Result<TrackId, CompanionError>,
) -> Result<ServerMirrorReport, CompanionError> {
    let mut report = ServerMirrorReport {
        missing_vibes: plan.missing_vibes.clone(),
        ..ServerMirrorReport::default()
    };
    // The library stores the paths the system reports, and those differ from
    // what was typed if the folder is reached through a link.
    let root = check_mirror_folder(ctx.roots, Path::new(&ctx.config.root))?;
    let root = root.as_path();
    let server_vibes: HashMap<&str, &str> = ctx
        .catalog
        .vibes
        .iter()
        .map(|v| (v.slug.as_str(), v.path.as_str()))
        .collect();
    let by_remote: HashMap<RemoteTrackId, &CatalogTrack> = ctx
        .catalog
        .tracks
        .iter()
        .map(|t| (t.remote_track_id, t))
        .collect();
    let vibes_of = |remote: RemoteTrackId| -> &[String] {
        by_remote
            .get(&remote)
            .map_or(&[][..], |t| t.vibe_slugs.as_slice())
    };
    // Links and states that need no download.
    for (track, remote, hash) in &plan.link {
        ctx.lib.link_mirror_track(
            &ctx.config.host_id,
            *track,
            *remote,
            Some(hash),
            MirrorState::Linked,
        )?;
        union_vibes(ctx.lib, *track, vibes_of(*remote), &server_vibes)?;
        report.linked += 1;
    }
    // The link goes to the new server track and keeps its file and track.
    for (track, remote, hash) in &plan.moved {
        ctx.lib.link_mirror_track(
            &ctx.config.host_id,
            *track,
            *remote,
            Some(hash),
            MirrorState::Linked,
        )?;
        union_vibes(ctx.lib, *track, vibes_of(*remote), &server_vibes)?;
        report.moved += 1;
    }
    // Audio that replaced another's on the server, and is here already.
    for (old, new, remote, hash) in &plan.replaced {
        ctx.lib
            .supersede_mirror_track(&ctx.config.host_id, *old, *new, *remote, hash)?;
        union_vibes(ctx.lib, *new, vibes_of(*remote), &server_vibes)?;
        report.superseded += 1;
        report.linked += 1;
    }
    for track in &plan.gone {
        ctx.lib.set_mirror_state(*track, MirrorState::Gone)?;
        report.gone += 1;
    }
    for track in &plan.back {
        ctx.lib.set_mirror_state(*track, MirrorState::Linked)?;
    }

    let check_folder = || check_mirror_folder(ctx.roots, Path::new(&ctx.config.root));
    let jobs: Vec<(Option<TrackId>, &PlannedDownload)> = plan
        .superseded
        .iter()
        .map(|(old, d)| (Some(*old), d))
        .chain(plan.download.iter().map(|d| (None, d)))
        .collect();
    map_server_vibes(ctx.lib, &ctx.config.host_id, ctx.catalog)?;

    let total = jobs.len() as u64;
    let fits = |bytes: u64| has_room((ctx.free_space)(root), bytes);
    if !plan_fits(plan, root, (ctx.free_space)(root)) {
        report.out_of_space = true;
        return Ok(report);
    }
    for (done, (old, job)) in jobs.into_iter().enumerate() {
        if ctx.cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        (ctx.on_progress)(&MirrorProgress {
            done: done as u64,
            total,
            file_name: job.file_name.clone(),
        });
        if !fits(bytes_needed(root, job)) {
            report.out_of_space = true;
            break;
        }
        // One file that can't be mirrored doesn't stop the others.
        match mirror_one(ctx, root, &part_of(root, job), old, job, ingest) {
            Ok((track, downloaded)) => {
                union_vibes(ctx.lib, track, vibes_of(job.remote_track_id), &server_vibes)?;
                report.superseded += u64::from(old.is_some());
                if downloaded {
                    report.downloaded += 1;
                    report.bytes_downloaded += job.file_size;
                } else {
                    report.linked += 1;
                }
            }
            Err(err) => {
                report.failed.push(ServerMirrorFailure {
                    remote_track_id: job.remote_track_id,
                    file_name: job.file_name.clone(),
                    reason: err.to_string(),
                });
                // A server that is gone would fail every file that is left,
                // each after its own timeout, so the pass ends.
                if let Some(reason) = stop_reason(&err, &check_folder, &|| ctx.client.health()) {
                    report.stopped = Some(reason);
                    break;
                }
            }
        }
    }
    map_server_vibes(ctx.lib, &ctx.config.host_id, ctx.catalog)?;
    // Tell the server which catalog this Mac has seen, so that it can notice a
    // restored backup when the edits are sent next time. Not after a pass that
    // stopped early: it has seen the catalog, but did not act on all of it.
    if !report.cancelled && report.stopped.is_none() && !report.out_of_space {
        // The revision goes first, then its epoch, as `import_catalog` does:
        // a failure in between leaves a revision with the epoch before it.
        let client = ctx.lib.companion_client();
        client.update_companion_host_sync(&ctx.config.host_id, ctx.catalog.server_rev)?;
        if !ctx.catalog.catalog_epoch.is_empty() {
            client.set_companion_host_epoch(&ctx.config.host_id, &ctx.catalog.catalog_epoch)?;
        }
    }
    (ctx.on_progress)(&MirrorProgress {
        done: total,
        total,
        file_name: String::new(),
    });
    Ok(report)
}

/// Whether a pass should end after `error` on one file, and why, in words for
/// the user. `folder` checks the mirror folder and `health` asks the server if
/// it is there, and each is called only when the error needs it.
///
/// One file that fails does not end a pass. These do: the folder is gone (an
/// unplugged disk is noticed after any failure), the server does not know this
/// Mac any more, and a network failure with a server that then does not answer
/// either. A network failure with a server that does answer is that file's.
fn stop_reason(
    error: &CompanionError,
    folder: &dyn Fn() -> Result<PathBuf, CompanionError>,
    health: &dyn Fn() -> Result<crate::protocol::HealthResponse, CompanionError>,
) -> Option<String> {
    const REVOKED: &str = "The server no longer accepts this Mac, so its pairing was probably revoked. Use Reconnect with a new pairing code.";
    if let Err(gone) = folder() {
        return Some(format!("{gone}."));
    }
    match error {
        CompanionError::Unauthorized => Some(REVOKED.to_owned()),
        CompanionError::Http(_) => match health() {
            Ok(_) => None,
            Err(CompanionError::Unauthorized) => Some(REVOKED.to_owned()),
            Err(_) => Some(
                "The server isn't answering. Check that it is on and reachable, then mirror again."
                    .to_owned(),
            ),
        },
        _ => None,
    }
}

/// Gets one track into the folder, the library, and its link. Returns the
/// track, and whether it had to be downloaded.
fn mirror_one(
    ctx: &MirrorRunContext<'_>,
    root: &Path,
    part: &Path,
    old: Option<TrackId>,
    job: &PlannedDownload,
    ingest: &mut dyn FnMut(&Path) -> Result<TrackId, CompanionError>,
) -> Result<(TrackId, bool), CompanionError> {
    let audio = Path::new(&job.file_name)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(overtone_model::is_audio_extension);
    if !audio {
        return Err(CompanionError::Mirror(
            "its name is not that of an audio file".to_owned(),
        ));
    }
    let placed = already_placed(ctx.lib, root, job)?;
    let downloaded = placed.is_none();
    let path = match placed {
        Some(path) => path,
        None => download_one(ctx.client, root, ctx.roots, part, job)?,
    };
    let track = ingest(&path)?;
    match old {
        Some(old) => ctx.lib.supersede_mirror_track(
            &ctx.config.host_id,
            old,
            track,
            job.remote_track_id,
            &job.audio_hash,
        )?,
        None => ctx.lib.link_mirror_track(
            &ctx.config.host_id,
            track,
            job.remote_track_id,
            Some(&job.audio_hash),
            MirrorState::Linked,
        )?,
    }
    Ok((track, downloaded))
}

/// Downloads a track next to its final place, checks it, and gives it a name
/// that is free. Returns its path as the system reports it, which is not always
/// the name it was given: HFS+ stores accented letters in its own form.
fn download_one(
    client: &CompanionClient,
    root: &Path,
    roots: &ProtectedRoots,
    part: &Path,
    job: &PlannedDownload,
) -> Result<PathBuf, CompanionError> {
    let io = |path: &Path, source| CompanionError::Io {
        path: path.to_path_buf(),
        source,
    };
    // Writing through a link would change a file somewhere else.
    if part.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(io(
            part,
            std::io::Error::other("something that is not a partial download has its name"),
        ));
    }
    client.download_original_resumable(job.remote_track_id, part)?;
    if hash_of(part).as_deref() != Some(&job.audio_hash) {
        // Our own partial file, never the user's: not the audio the server
        // promised, so it is thrown away and fetched again next time.
        let _ = std::fs::remove_file(part);
        return Err(CompanionError::Mirror(
            "the download did not match the server's audio".to_owned(),
        ));
    }
    let dest = free_name(root, &job.file_name).ok_or_else(|| {
        io(
            root,
            std::io::Error::other(format!("too many files are named {}", job.file_name)),
        )
    })?;
    overtone_fs::create_new_via_temp(roots, &dest, |temp| {
        std::fs::rename(part, temp).map_err(|source| overtone_fs::FsError::io(part, source))
    })
    .map_err(|err| CompanionError::Mirror(err.to_string()))?;
    dest.canonicalize().map_err(|source| io(&dest, source))
}

/// Remembers which Vibe here is which on the server, so edits name it by the
/// server's ID and survive a rename there. A Vibe that is matched already stays
/// matched; others are matched by name.
fn map_server_vibes(
    lib: &Library,
    host_id: &HostId,
    catalog: &CatalogResponse,
) -> Result<(), CompanionError> {
    let mut map = lib.companion_client().companion_vibe_map(host_id)?;
    map.retain(|remote, _| catalog.vibes.iter().any(|v| v.remote_vibe_id == *remote));
    let mut used: HashSet<VibeId> = map.values().copied().collect();
    let by_slug: HashMap<String, VibeId> = lib
        .vibes()?
        .into_iter()
        .map(|v| (v.path.slug(), v.id))
        .collect();
    for vibe in &catalog.vibes {
        if let Some(local) = by_slug.get(&vibe.slug)
            && !map.contains_key(&vibe.remote_vibe_id)
            && used.insert(*local)
        {
            map.insert(vibe.remote_vibe_id, *local);
        }
    }
    Ok(lib
        .companion_client()
        .replace_companion_vibe_map(host_id, &map)?)
}

/// Adds the server's Vibes for a track to it here, creating the Vibes if
/// needed, and removes nothing.
fn union_vibes(
    lib: &Library,
    track: TrackId,
    slugs: &[String],
    server_vibes: &HashMap<&str, &str>,
) -> Result<(), CompanionError> {
    for slug in slugs {
        let Some(path) = server_vibes.get(slug.as_str()) else {
            continue;
        };
        let Ok(path) = VibePath::parse(path) else {
            continue;
        };
        let vibe = lib.create_vibe(&path)?;
        lib.assign_vibe(&[track], vibe.id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ends_a_pass_and_what_is_one_files_trouble() {
        let folder_ok = || Ok(PathBuf::from("/m"));
        let folder_gone = || {
            Err(CompanionError::MirrorFolder {
                path: PathBuf::from("/m"),
                reason: "it does not exist. If it is on a disk of its own, connect the disk"
                    .to_owned(),
            })
        };
        let health_ok = || {
            Ok(crate::protocol::HealthResponse {
                protocol_version: 1,
                host_id: HostId::new("h"),
                host_name: "Pi".to_owned(),
                server_rev: 1,
                track_count: 0,
                transcode_available: false,
            })
        };
        let health_down = || Err(CompanionError::Http("connection refused".to_owned()));
        let health_revoked = || Err(CompanionError::Unauthorized);
        let http = || CompanionError::Http("reset".to_owned());
        let broken_file = || CompanionError::Mirror("the download did not match".to_owned());

        let stop = |error: &CompanionError,
                    folder: &dyn Fn() -> Result<PathBuf, CompanionError>,
                    health: &dyn Fn()
            -> Result<crate::protocol::HealthResponse, CompanionError>| {
            stop_reason(error, folder, health)
        };
        assert!(
            stop(&CompanionError::Unauthorized, &folder_ok, &health_ok)
                .expect("revoked")
                .contains("Reconnect")
        );
        assert!(
            stop(&http(), &folder_ok, &health_down)
                .expect("down")
                .contains("isn't answering")
        );
        assert!(
            stop(&http(), &folder_ok, &health_revoked)
                .expect("revoked")
                .contains("Reconnect")
        );
        assert!(
            stop(&broken_file(), &folder_gone, &health_ok)
                .expect("folder")
                .contains("connect the disk")
        );
        // One file's trouble: the server answers, or the error is not about the network.
        assert_eq!(stop(&http(), &folder_ok, &health_ok), None);
        assert_eq!(stop(&broken_file(), &folder_ok, &health_down), None);
        assert_eq!(
            stop(
                &CompanionError::TrackNotFound(RemoteTrackId(1)),
                &folder_ok,
                &health_down
            ),
            None
        );
        assert_eq!(
            stop(
                &CompanionError::HttpStatus {
                    status: 500,
                    body: String::new()
                },
                &folder_ok,
                &health_down
            ),
            None
        );
    }
}
