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
//! - **Free space is checked before each download.**
//!
//! [`plan_mirror`] decides what to do from data alone. [`run_mirror`] does it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use overtone_fs::ProtectedRoots;
use overtone_library::{Library, MirrorConfig, MirrorLink, MirrorState};
use overtone_model::{TrackId, VibePath};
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
    /// The pass stopped because the disk is too full for the next file.
    pub out_of_space: bool,
    pub cancelled: bool,
    pub bytes_downloaded: u64,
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

/// A name in `dir` that does not exist yet: the file's own name, or `name (2)`,
/// `name (3)`, and so on.
fn free_name(dir: &Path, file_name: &str) -> PathBuf {
    let name = safe_file_name(file_name);
    let first = dir.join(&name);
    if !first.exists() {
        return first;
    }
    let path = Path::new(&name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("track");
    let ext = path.extension().and_then(|e| e.to_str());
    (2..10_000u32)
        .map(|n| match ext {
            Some(ext) => dir.join(format!("{stem} ({n}).{ext}")),
            None => dir.join(format!("{stem} ({n})")),
        })
        .find(|candidate| !candidate.exists())
        .unwrap_or(first)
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
    let root = Path::new(&config.root);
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
    let total = jobs.len() as u64;
    std::fs::create_dir_all(root).map_err(|source| CompanionError::Io {
        path: root.to_path_buf(),
        source,
    })?;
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
        let part = root.join(format!(".{}.part", job.audio_hash.replace([':', '/'], "_")));
        // A partial file from an earlier attempt counts towards the space needed.
        let have = std::fs::metadata(&part).map_or(0, |m| m.len());
        let needed = job.file_size.saturating_sub(have) + FREE_SPACE_MARGIN_BYTES;
        if free_space(root).is_some_and(|free| free < needed) {
            report.out_of_space = true;
            break;
        }
        let fail = |reason: String| ServerMirrorFailure {
            remote_track_id: job.remote_track_id,
            file_name: job.file_name.clone(),
            reason,
        };
        if let Err(err) = client.download_original_resumable(job.remote_track_id, &part) {
            report.failed.push(fail(err.to_string()));
            continue;
        }
        let verified =
            overtone_audio::hash::hash_payload(&part).is_ok_and(|h| h.hash == job.audio_hash);
        if !verified {
            // Our own partial file, never the user's: not the audio the
            // server promised, so it is thrown away and fetched again next time.
            let _ = std::fs::remove_file(&part);
            report.failed.push(fail(
                "the download did not match the server's audio".to_owned(),
            ));
            continue;
        }
        let dest = free_name(root, &job.file_name);
        let placed = overtone_fs::create_new_via_temp(ProtectedRoots::global(), &dest, |temp| {
            std::fs::rename(&part, temp).map_err(|source| overtone_fs::FsError::io(&part, source))
        });
        if let Err(err) = placed {
            report.failed.push(fail(err.to_string()));
            continue;
        }
        let track = ingest(&dest)?;
        match old {
            Some(old) => {
                lib.supersede_mirror_track(
                    &config.host_id,
                    old,
                    track,
                    job.remote_track_id,
                    &job.audio_hash,
                )?;
                report.superseded += 1;
            }
            None => lib.link_mirror_track(
                &config.host_id,
                track,
                job.remote_track_id,
                Some(&job.audio_hash),
                MirrorState::Linked,
            )?,
        }
        union_vibes(lib, track, vibes_of(job.remote_track_id), &server_vibes)?;
        report.downloaded += 1;
        report.bytes_downloaded += job.file_size;
    }
    on_progress(&MirrorProgress {
        done: total,
        total,
        file_name: String::new(),
    });
    Ok(report)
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
        .filter(|disk| canonical.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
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
            assert_eq!(free_name(dir, name).parent(), Some(dir));
        }
    }

    #[test]
    fn names_that_are_taken_get_a_number() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.flac"), b"1").expect("write");
        std::fs::write(dir.path().join("a (2).flac"), b"2").expect("write");
        assert_eq!(
            free_name(dir.path(), "a.flac"),
            dir.path().join("a (3).flac")
        );
        assert_eq!(free_name(dir.path(), "b.flac"), dir.path().join("b.flac"));
    }
}
