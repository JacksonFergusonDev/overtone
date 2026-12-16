//! Mirror mode: a Mac keeps real copies of a home server's tracks in a folder
//! of its own, so Serato, Rekordbox, and Traktor can point at stable paths.
//!
//! The rules, which the tests check:
//!
//! - **Nothing is ever deleted, overwritten, or moved.** A file is placed only
//!   under a name that is free, by a no-clobber rename. A track the server
//!   dropped stays on disk and is flagged `gone`. A track whose audio the server
//!   changed is downloaded again as a new file, and the old file stays, flagged
//!   `superseded`.
//! - **Only the exact audio is accepted.** A download is checked against the
//!   server's audio hash before it takes its place.
//! - **Existing files are matched, not duplicated.** A local track with the
//!   same audio hash becomes the link, with no download. If two local tracks
//!   share the hash, or the server has none, nothing is linked automatically.
//! - **A pass that does not fit on the disk downloads nothing,** and free space
//!   is checked again before each file.
//! - **The folder must be there.** Overtone does not create it, because a folder
//!   that is missing usually means a disk that is not connected.
//!
//! [`plan_mirror`] decides what to do from data alone. [`run_mirror`] does it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use overtone_fs::ProtectedRoots;
use overtone_library::{Library, MirrorConfig, MirrorLink, MirrorState};
use overtone_model::{TrackId, VibeId, VibePath};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CompanionError;
use crate::client::CompanionClient;
use crate::protocol::{CatalogResponse, CatalogTrack};

/// Free space to leave on the disk beyond the files being downloaded.
pub const FREE_SPACE_MARGIN_BYTES: u64 = 256 * 1024 * 1024;

/// A server track to download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlannedDownload {
    pub remote_track_id: i64,
    pub file_name: String,
    pub file_size: u64,
    /// The audio hash the downloaded file must have.
    pub audio_hash: String,
}

/// A server track that was not linked or downloaded, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Unmatched {
    pub remote_track_id: i64,
    pub file_name: String,
    pub reason: String,
}

/// What a mirror pass would do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorPlan {
    /// Local tracks that already are the server's track: `(local track, server track, audio hash)`.
    pub link: Vec<(TrackId, i64, String)>,
    /// Server tracks not on this Mac yet.
    pub download: Vec<PlannedDownload>,
    /// Server tracks whose audio changed: download the new audio as a new file,
    /// then flag the old track (the `TrackId`) superseded.
    pub superseded: Vec<(TrackId, PlannedDownload)>,
    /// Linked tracks the server no longer has. Their files stay.
    pub gone: Vec<TrackId>,
    /// Linked or gone tracks the server has again with the same audio.
    pub back: Vec<TrackId>,
    /// Server tracks left for the user to sort out.
    pub unmatched: Vec<Unmatched>,
    /// Server tracks that are mirrored already.
    pub already: u64,
}

impl MirrorPlan {
    /// Bytes to download.
    #[must_use]
    pub fn download_bytes(&self) -> u64 {
        self.download
            .iter()
            .chain(self.superseded.iter().map(|(_, d)| d))
            .map(|d| d.file_size)
            .sum()
    }
}

fn selected(track: &CatalogTrack, config: &MirrorConfig) -> bool {
    config.all_tracks
        || track
            .vibe_slugs
            .iter()
            .any(|slug| config.vibe_slugs.contains(slug))
}

/// Decides what mirroring needs, from the server's catalog, the links so far,
/// and a lookup of local tracks by audio hash. Pure: it reads nothing and
/// changes nothing.
#[must_use]
pub fn plan_mirror(
    catalog: &CatalogResponse,
    links: &[MirrorLink],
    config: &MirrorConfig,
    local_by_hash: &dyn Fn(&str) -> Vec<TrackId>,
) -> MirrorPlan {
    let mut plan = MirrorPlan::default();
    let current: HashMap<i64, &MirrorLink> = links
        .iter()
        .filter(|link| link.state != MirrorState::Superseded)
        .map(|link| (link.remote_track_id, link))
        .collect();
    let on_server: HashMap<i64, &CatalogTrack> = catalog
        .tracks
        .iter()
        .filter(|t| t.missing_since.is_none())
        .map(|t| (t.remote_track_id, t))
        .collect();

    // Tracks the server no longer has, and ones that came back.
    for link in links {
        match (link.state, on_server.get(&link.remote_track_id)) {
            (MirrorState::Linked, None) => plan.gone.push(link.track_id),
            (MirrorState::Gone, Some(track))
                if track.audio_hash.is_some() && track.audio_hash == link.remote_audio_hash =>
            {
                plan.back.push(link.track_id);
            }
            _ => {}
        }
    }

    let mut claimed: HashSet<TrackId> = HashSet::new();
    for track in &catalog.tracks {
        if track.missing_since.is_some() || !selected(track, config) {
            continue;
        }
        let name = track.file_name.clone();
        let unmatched = |reason: &str| Unmatched {
            remote_track_id: track.remote_track_id,
            file_name: name.clone(),
            reason: reason.to_owned(),
        };
        let Some(hash) = track.audio_hash.as_deref() else {
            plan.unmatched.push(unmatched(
                "The server has no audio hash for this track, so a copy can't be checked.",
            ));
            continue;
        };
        let download = PlannedDownload {
            remote_track_id: track.remote_track_id,
            file_name: name.clone(),
            file_size: track.file_size,
            audio_hash: hash.to_owned(),
        };
        if let Some(link) = current.get(&track.remote_track_id) {
            if link.remote_audio_hash.as_deref() == Some(hash) {
                plan.already += 1;
            } else {
                plan.superseded.push((link.track_id, download));
            }
            continue;
        }
        let candidates: Vec<TrackId> = local_by_hash(hash)
            .into_iter()
            .filter(|id| !claimed.contains(id))
            .collect();
        match candidates.as_slice() {
            [] => plan.download.push(download),
            [only] => {
                claimed.insert(*only);
                plan.link.push((*only, track.remote_track_id, hash.to_owned()));
            }
            _ => plan.unmatched.push(unmatched(
                "Several tracks on this Mac have this audio, so none was picked. Remove the duplicates or link one by hand.",
            )),
        }
    }
    plan
}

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
    pub remote_track_id: i64,
    pub file_name: String,
    pub reason: String,
}

/// What a pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ServerMirrorReport {
    pub linked: u64,
    pub downloaded: u64,
    pub superseded: u64,
    pub gone: u64,
    pub failed: Vec<ServerMirrorFailure>,
    /// The disk is too full: nothing was downloaded, or, if something else
    /// filled it meanwhile, the pass stopped before the next file.
    pub out_of_space: bool,
    pub cancelled: bool,
    pub bytes_downloaded: u64,
    /// Edits made here that the server took.
    pub edits_sent: u64,
    /// Edits made here that the server turned down (listed in the status).
    pub edits_rejected: u64,
}

/// Free bytes on the disk holding a folder, or `None` if unknown (then the
/// check is skipped).
pub type FreeSpace<'a> = &'a dyn Fn(&Path) -> Option<u64>;

/// Makes a server's file name safe as a name in the mirror folder: no
/// separators or control characters, no leading dot, not empty.
fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_owned();
    if cleaned.is_empty() {
        "track".to_owned()
    } else {
        cleaned
    }
}

/// The longest file name, in bytes, that every disk takes.
const MAX_NAME_BYTES: usize = 255;

/// Names for a file in `dir`, in the order they are tried: its own name, then
/// `name (2)`, `name (3)`, and so on.
fn names(dir: &Path, file_name: &str) -> impl Iterator<Item = PathBuf> {
    let name = safe_file_name(file_name);
    let path = Path::new(&name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("track")
        .to_owned();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map_or_else(String::new, |e| format!(".{e}"));
    let dir = dir.to_path_buf();
    (1..10_000u32).map(move |n| {
        let number = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let room = MAX_NAME_BYTES.saturating_sub(number.len() + ext.len());
        let stem = &stem[..stem.floor_char_boundary(room)];
        dir.join(format!("{stem}{number}{ext}"))
    })
}

/// Whether anything is at `path`, including a link that leads nowhere.
fn taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// The first of [`names`] that does not exist yet.
fn free_name(dir: &Path, file_name: &str) -> Option<PathBuf> {
    names(dir, file_name).find(|candidate| !taken(candidate))
}

fn hash_of(path: &Path) -> Option<String> {
    overtone_audio::hash::hash_payload(path)
        .ok()
        .map(|payload| payload.hash)
}

/// A file in `dir` that already is the download, under one of the names it
/// would get: an earlier pass placed it and stopped before adding it to the
/// library. One that is the copy of another server track doesn't count.
fn already_placed(
    lib: &Library,
    dir: &Path,
    job: &PlannedDownload,
) -> Result<Option<PathBuf>, CompanionError> {
    for path in names(dir, &job.file_name).take_while(|path| taken(path)) {
        let same_size = path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == job.file_size);
        if !same_size || hash_of(&path).as_deref() != Some(&job.audio_hash) {
            continue;
        }
        let Ok(path) = path.canonicalize() else {
            continue;
        };
        let linked = match lib.track_by_path(&path.to_string_lossy())? {
            Some(track) => lib.mirror_link_for_track(track.id)?.is_some(),
            None => false,
        };
        if !linked {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// The mirror folder as the system names it, if files may go there. It must
/// exist: a missing folder usually means a disk that is not connected, and
/// creating it would fill the Mac's own disk instead.
pub fn check_mirror_folder(roots: &ProtectedRoots, root: &Path) -> Result<PathBuf, CompanionError> {
    let folder = |reason: String| CompanionError::MirrorFolder {
        path: root.to_path_buf(),
        reason,
    };
    roots.check(root).map_err(|err| folder(err.to_string()))?;
    let canonical = root.canonicalize().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            folder("it does not exist. If it is on a disk of its own, connect the disk".to_owned())
        } else {
            folder(err.to_string())
        }
    })?;
    roots
        .check(&canonical)
        .map_err(|err| folder(err.to_string()))?;
    if !canonical.is_dir() {
        return Err(folder("it is not a folder".to_owned()));
    }
    Ok(canonical)
}

/// Does what `plan` says. `ingest` adds a finished file to the library and
/// returns its track (the desktop app scans it with `overtone-core`).
///
/// Server Vibes are added to a track when it is first linked, and never taken
/// away. Edits made later on the server do not flow back here yet.
#[allow(clippy::too_many_arguments)]
pub fn run_mirror(
    lib: &Library,
    client: &CompanionClient,
    catalog: &CatalogResponse,
    config: &MirrorConfig,
    plan: &MirrorPlan,
    free_space: FreeSpace<'_>,
    ingest: &mut dyn FnMut(&Path) -> Result<TrackId, CompanionError>,
    on_progress: &dyn Fn(&MirrorProgress),
    cancel: &AtomicBool,
) -> Result<ServerMirrorReport, CompanionError> {
    let mut report = ServerMirrorReport::default();
    // The library stores the paths the system reports, and those differ from
    // what was typed if the folder is reached through a link.
    let root = check_mirror_folder(ProtectedRoots::global(), Path::new(&config.root))?;
    let root = root.as_path();
    let server_vibes: HashMap<&str, &str> = catalog
        .vibes
        .iter()
        .map(|v| (v.slug.as_str(), v.path.as_str()))
        .collect();
    let by_remote: HashMap<i64, &CatalogTrack> = catalog
        .tracks
        .iter()
        .map(|t| (t.remote_track_id, t))
        .collect();
    let vibes_of = |remote: i64| -> &[String] {
        by_remote
            .get(&remote)
            .map_or(&[][..], |t| t.vibe_slugs.as_slice())
    };
    // Links and states that need no download.
    for (track, remote, hash) in &plan.link {
        lib.link_mirror_track(
            &config.host_id,
            *track,
            *remote,
            Some(hash),
            MirrorState::Linked,
        )?;
        union_vibes(lib, *track, vibes_of(*remote), &server_vibes)?;
        report.linked += 1;
    }
    for track in &plan.gone {
        lib.set_mirror_state(*track, MirrorState::Gone)?;
        report.gone += 1;
    }
    for track in &plan.back {
        lib.set_mirror_state(*track, MirrorState::Linked)?;
    }

    let jobs: Vec<(Option<TrackId>, &PlannedDownload)> = plan
        .superseded
        .iter()
        .map(|(old, d)| (Some(*old), d))
        .chain(plan.download.iter().map(|d| (None, d)))
        .collect();
    map_server_vibes(lib, &config.host_id, catalog)?;

    let total = jobs.len() as u64;
    let part_of = |job: &PlannedDownload| {
        root.join(format!(".{}.part", job.audio_hash.replace([':', '/'], "_")))
    };
    // A partial file from an earlier attempt counts towards the space needed.
    let needed = |job: &PlannedDownload| {
        let have = part_of(job).symlink_metadata().map_or(0, |m| m.len());
        job.file_size.saturating_sub(have)
    };
    let fits = |bytes: u64| {
        free_space(root).is_none_or(|free| free >= bytes.saturating_add(FREE_SPACE_MARGIN_BYTES))
    };
    let all: u64 = jobs.iter().map(|(_, job)| needed(job)).sum();
    if all > 0 && !fits(all) {
        report.out_of_space = true;
        return Ok(report);
    }
    for (done, (old, job)) in jobs.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        on_progress(&MirrorProgress {
            done: done as u64,
            total,
            file_name: job.file_name.clone(),
        });
        if !fits(needed(job)) {
            report.out_of_space = true;
            break;
        }
        // One file that can't be mirrored doesn't stop the others.
        match mirror_one(lib, client, config, root, &part_of(job), old, job, ingest) {
            Ok((track, downloaded)) => {
                union_vibes(lib, track, vibes_of(job.remote_track_id), &server_vibes)?;
                report.superseded += u64::from(old.is_some());
                if downloaded {
                    report.downloaded += 1;
                    report.bytes_downloaded += job.file_size;
                } else {
                    report.linked += 1;
                }
            }
            Err(err) => report.failed.push(ServerMirrorFailure {
                remote_track_id: job.remote_track_id,
                file_name: job.file_name.clone(),
                reason: err.to_string(),
            }),
        }
    }
    map_server_vibes(lib, &config.host_id, catalog)?;
    on_progress(&MirrorProgress {
        done: total,
        total,
        file_name: String::new(),
    });
    Ok(report)
}

/// Gets one track into the folder, the library, and its link. Returns the
/// track, and whether it had to be downloaded.
#[allow(clippy::too_many_arguments)]
fn mirror_one(
    lib: &Library,
    client: &CompanionClient,
    config: &MirrorConfig,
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
    let placed = already_placed(lib, root, job)?;
    let downloaded = placed.is_none();
    let path = match placed {
        Some(path) => path,
        None => download_one(client, root, part, job)?,
    };
    let track = ingest(&path)?;
    match old {
        Some(old) => lib.supersede_mirror_track(
            &config.host_id,
            old,
            track,
            job.remote_track_id,
            &job.audio_hash,
        )?,
        None => lib.link_mirror_track(
            &config.host_id,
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
    overtone_fs::create_new_via_temp(ProtectedRoots::global(), &dest, |temp| {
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
    host_id: &str,
    catalog: &CatalogResponse,
) -> Result<(), CompanionError> {
    let mut map = lib.companion_vibe_map(host_id)?;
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
    Ok(lib.replace_companion_vibe_map(host_id, &map)?)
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

/// Free bytes on the disk that holds `path` (or its nearest existing parent),
/// from the operating system.
#[must_use]
pub fn disk_free_space(path: &Path) -> Option<u64> {
    let mut existing = path;
    while !existing.exists() {
        existing = existing.parent()?;
    }
    let canonical = existing.canonicalize().ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    disks
        .iter()
        .filter(|disk| same_disk(&canonical, disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}

/// Compares devices, not paths: the list leaves out some disks, and by path a
/// folder on one of those looks like it is on the system disk.
#[cfg(unix)]
fn same_disk(path: &Path, mount_point: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let device = |path: &Path| path.metadata().ok().map(|m| m.dev());
    device(path).is_some() && device(path) == device(mount_point)
}

#[cfg(not(unix))]
fn same_disk(path: &Path, mount_point: &Path) -> bool {
    path.starts_with(mount_point)
}

#[cfg(test)]
mod tests {
    use overtone_model::{AudioProperties, TrackTags};

    use super::*;

    fn remote(id: i64, hash: Option<&str>, missing: bool, vibes: &[&str]) -> CatalogTrack {
        CatalogTrack {
            remote_track_id: id,
            file_name: format!("{id}.flac"),
            file_size: 10,
            modified_at: 0,
            audio_hash: hash.map(ToOwned::to_owned),
            properties: AudioProperties::default(),
            tags: TrackTags::default(),
            key_bpm: Vec::new(),
            grid_review: None,
            vibe_slugs: vibes.iter().map(ToString::to_string).collect(),
            quality: None,
            loudness: None,
            field_overrides: Vec::new(),
            waveform_at: None,
            added_at: 0,
            missing_since: missing.then_some(1),
        }
    }

    fn catalog(tracks: Vec<CatalogTrack>) -> CatalogResponse {
        CatalogResponse {
            protocol_version: 1,
            host_id: "h".to_owned(),
            server_rev: 1,
            catalog_epoch: String::new(),
            unchanged: false,
            vibes: Vec::new(),
            tracks,
        }
    }

    fn link(track: i64, remote: i64, hash: &str, state: MirrorState) -> MirrorLink {
        MirrorLink {
            track_id: TrackId(track),
            remote_track_id: remote,
            remote_audio_hash: Some(hash.to_owned()),
            state,
            linked_at: 0,
        }
    }

    fn all() -> MirrorConfig {
        MirrorConfig {
            host_id: "h".to_owned(),
            root: "/m".to_owned(),
            all_tracks: true,
            vibe_slugs: Vec::new(),
        }
    }

    #[test]
    fn links_follow_the_server_catalog() {
        let catalog = catalog(vec![
            remote(1, Some("h1"), false, &[]),     // still there, same audio
            remote(3, Some("h3"), false, &[]),     // was gone, is back
            remote(4, Some("h4-new"), false, &[]), // audio changed
            remote(5, Some("h5"), true, &[]),      // the server flags it missing
        ]);
        let links = [
            link(10, 1, "h1", MirrorState::Linked),
            link(11, 2, "h2", MirrorState::Linked), // 2 is not in the catalog
            link(12, 3, "h3", MirrorState::Gone),
            link(13, 4, "h4", MirrorState::Linked),
            link(14, 5, "h5", MirrorState::Linked),
        ];
        let plan = plan_mirror(&catalog, &links, &all(), &|_| Vec::new());
        // The track that came back counts as mirrored again.
        assert_eq!(plan.already, 2);
        assert_eq!(plan.gone, [TrackId(11), TrackId(14)]);
        assert_eq!(plan.back, [TrackId(12)]);
        assert_eq!(plan.superseded.len(), 1);
        assert_eq!(plan.superseded[0].0, TrackId(13));
        assert!(plan.download.is_empty() && plan.link.is_empty());
    }

    #[test]
    fn one_local_track_is_claimed_by_one_server_track_only() {
        let catalog = catalog(vec![
            remote(1, Some("same"), false, &[]),
            remote(2, Some("same"), false, &[]),
        ]);
        let plan = plan_mirror(&catalog, &[], &all(), &|_| vec![TrackId(7)]);
        assert_eq!(plan.link.len(), 1);
        assert_eq!(plan.download.len(), 1, "the second has no local track left");
    }

    #[test]
    fn a_server_file_name_cannot_leave_the_folder() {
        for name in [
            "../../etc/passwd",
            "..\\evil.flac",
            "/abs/path.flac",
            ".hidden.flac",
            "",
        ] {
            let safe = safe_file_name(name);
            assert!(!safe.contains('/') && !safe.contains('\\'), "{safe}");
            assert!(!safe.starts_with('.') && !safe.is_empty(), "{safe}");
            let dir = Path::new("/mirror");
            assert_eq!(free_name(dir, name).expect("free").parent(), Some(dir));
        }
    }

    // Only where the app runs: a Linux container's root is not a listed disk.
    #[cfg(target_os = "macos")]
    #[test]
    fn free_space_is_known_for_a_folder_on_the_system_disk() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(disk_free_space(dir.path()).is_some_and(|free| free > 0));
        assert!(disk_free_space(&dir.path().join("not/there yet")).is_some());
    }

    #[test]
    fn names_that_are_taken_get_a_number() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.flac"), b"1").expect("write");
        std::fs::write(dir.path().join("a (2).flac"), b"2").expect("write");
        let free = |name: &str| free_name(dir.path(), name).expect("free");
        assert_eq!(free("a.flac"), dir.path().join("a (3).flac"));
        assert_eq!(free("b.flac"), dir.path().join("b.flac"));

        // A link that leads nowhere takes a name too.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/nowhere", dir.path().join("b.flac")).expect("link");
            assert_eq!(free("b.flac"), dir.path().join("b (2).flac"));
        }

        // A name as long as disks allow makes room for its number.
        let long = format!("{}.flac", "é".repeat(125));
        assert_eq!(free(&long), dir.path().join(&long));
        std::fs::write(dir.path().join(&long), b"1").expect("write");
        let numbered = free(&long);
        assert!(numbered.to_string_lossy().ends_with("é (2).flac"));
        std::fs::write(&numbered, b"2").expect("the disk takes the name");
    }

    #[test]
    fn the_folder_must_exist_and_not_be_protected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path().canonicalize().expect("canonical");
        let music = base.join("Music");
        std::fs::create_dir(&music).expect("mkdir");
        let none = ProtectedRoots::none();
        assert_eq!(check_mirror_folder(&none, &music).expect("fine"), music);

        let missing = check_mirror_folder(&none, &base.join("Unplugged"));
        assert!(
            missing
                .expect_err("missing")
                .to_string()
                .contains("connect")
        );
        let file = base.join("file");
        std::fs::write(&file, b"").expect("write");
        check_mirror_folder(&none, &file).expect_err("a file");

        let guarded = ProtectedRoots::new([music.clone()]);
        check_mirror_folder(&guarded, &music).expect_err("protected");
        #[cfg(unix)]
        {
            let link = base.join("link");
            std::os::unix::fs::symlink(&music, &link).expect("link");
            check_mirror_folder(&guarded, &link).expect_err("protected through a link");
        }
    }
}
