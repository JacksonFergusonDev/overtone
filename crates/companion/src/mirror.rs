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
//!   same audio hash becomes the link, with no download, also when the server's
//!   audio for a track changed to one this Mac has. If more local tracks share
//!   the hash than the server has tracks for, or the server has no hash,
//!   nothing is linked automatically.
//! - **A track the server moved is the same track.** The server keys tracks by
//!   path, so a move there is a new server track with the same audio and the old
//!   one goes missing. A link whose server track is gone is pointed at the new
//!   one instead of downloading a second copy, so its file and its local track
//!   (which DJ software knows) stay.
//! - **A chosen Vibe follows a rename.** The choice is kept by slug and by the
//!   server's Vibe ID, which a rename does not change.
//! - **A pass ends when going on is pointless:** the token was revoked, the
//!   server stopped answering, or the folder is gone.
//! - **A pass that does not fit on the disk downloads nothing,** and free space
//!   is checked again before each file.
//! - **The folder must be there.** Overtone does not create it, because a folder
//!   that is missing usually means a disk that is not connected.
//!
//! [`plan_mirror`] decides what to do from data alone. [`run_mirror`] does it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use overtone_fs::ProtectedRoots;
use overtone_library::{CompanionHost, Library, MirrorConfig, MirrorLink, MirrorState};
use overtone_model::{TrackId, VibeId, VibePath};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CompanionError;
use crate::client::CompanionClient;
use crate::protocol::{CatalogResponse, CatalogTrack, CatalogVibe};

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
    /// Linked tracks whose server track went away and came back under a new ID
    /// with the same audio, which is what moving a file on the server does:
    /// `(local track, new server track, audio hash)`. The link is pointed at
    /// the new ID. No download, and the file and the local track stay.
    pub moved: Vec<(TrackId, i64, String)>,
    /// Server tracks not on this Mac yet.
    pub download: Vec<PlannedDownload>,
    /// Server tracks whose audio changed: download the new audio as a new file,
    /// then flag the old track (the `TrackId`) superseded.
    pub superseded: Vec<(TrackId, PlannedDownload)>,
    /// Server tracks whose audio changed to one this Mac has already: `(old local
    /// track, local track with the new audio, server track, audio hash)`. The
    /// link goes to the second and the first is flagged superseded. No download.
    pub replaced: Vec<(TrackId, TrackId, i64, String)>,
    /// Linked tracks the server no longer has. Their files stay.
    pub gone: Vec<TrackId>,
    /// Linked or gone tracks the server has again with the same audio.
    pub back: Vec<TrackId>,
    /// Server tracks left for the user to sort out.
    pub unmatched: Vec<Unmatched>,
    /// Server tracks that are mirrored already.
    pub already: u64,
    /// Chosen Vibes (by slug) that the server does not have, so nothing is
    /// mirrored for them.
    pub missing_vibes: Vec<String>,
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

/// A chosen server track with no file here yet that has its audio.
struct Wanted {
    download: PlannedDownload,
    /// The local track linked to it, which has the audio from before.
    old: Option<TrackId>,
}

/// Which local track each of `wanted`, which all want one audio, gets: a
/// position in `wanted` and a track from `copies`. `None` if there are more
/// copies than are wanted, because then it would be a guess which to leave out.
///
/// With enough takers every copy is used, so the only question is which goes
/// where, and they sound the same. A copy with the server's file name goes to
/// that track, so that tracks linked before find each other again.
fn share_out(wanted: &[&Wanted], copies: &[(TrackId, String)]) -> Option<HashMap<usize, TrackId>> {
    if copies.len() > wanted.len() {
        return None;
    }
    let mut given: HashMap<usize, TrackId> = HashMap::new();
    let mut left: Vec<&(TrackId, String)> = copies.iter().collect();
    for (index, want) in wanted.iter().enumerate() {
        let name = safe_file_name(&want.download.file_name);
        if let Some(same) = left.iter().position(|(_, copy)| *copy == name) {
            given.insert(index, left.remove(same).0);
        }
    }
    let mut left = left.into_iter();
    for index in 0..wanted.len() {
        if let std::collections::hash_map::Entry::Vacant(open) = given.entry(index)
            && let Some((copy, _)) = left.next()
        {
            open.insert(*copy);
        }
    }
    Some(given)
}

fn selected(track: &CatalogTrack, config: &MirrorConfig) -> bool {
    config.all_tracks
        || track
            .vibe_slugs
            .iter()
            .any(|slug| config.vibe_slugs.contains(slug))
}

/// Decides what mirroring needs, from the server's catalog, the links so far,
/// and a lookup of local tracks (with their file names) by audio hash, which also
/// returns the tracks that are linked already (see `Library::mirror_candidates_with_hash`). Pure:
/// it reads nothing and changes nothing.
#[must_use]
pub fn plan_mirror(
    catalog: &CatalogResponse,
    links: &[MirrorLink],
    config: &MirrorConfig,
    local_by_hash: &dyn Fn(&str) -> Vec<(TrackId, String)>,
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

    // A candidate with a link is the server's track moved if its server track
    // is gone, and is somebody else's if the server still has it.
    let link_of: HashMap<TrackId, &MirrorLink> = links
        .iter()
        .filter(|link| link.state != MirrorState::Superseded)
        .map(|link| (link.track_id, link))
        .collect();
    let replaced: HashSet<TrackId> = links
        .iter()
        .filter(|link| link.state == MirrorState::Superseded)
        .map(|link| link.track_id)
        .collect();

    // Linked to a server track that is gone, so free to be another's.
    let left_over = |id: &TrackId| {
        link_of
            .get(id)
            .is_some_and(|link| !on_server.contains_key(&link.remote_track_id))
    };

    let mut claimed: HashSet<TrackId> = HashSet::new();
    let mut wanted: Vec<Wanted> = Vec::new();
    // A file moved on the server is a new track there, without the Vibes of the
    // old one, so it is usually outside the choice. Its copy here is still its
    // copy: those are only looked at for moved links, after the chosen tracks.
    let (chosen, others): (Vec<&CatalogTrack>, Vec<&CatalogTrack>) = catalog
        .tracks
        .iter()
        .filter(|track| track.missing_since.is_none())
        .partition(|track| selected(track, config));
    let in_scope = chosen.len();
    let left_behind: HashSet<&str> = link_of
        .values()
        .filter(|link| !on_server.contains_key(&link.remote_track_id))
        .filter_map(|link| link.remote_audio_hash.as_deref())
        .collect();
    for (index, track) in chosen.into_iter().chain(others).enumerate() {
        let only_moved = index >= in_scope;
        // Most tracks outside the choice are not worth a lookup.
        if only_moved
            && (current.contains_key(&track.remote_track_id)
                || track
                    .audio_hash
                    .as_deref()
                    .is_none_or(|hash| !left_behind.contains(hash)))
        {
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
                wanted.push(Wanted {
                    download,
                    old: Some(link.track_id),
                });
            }
            continue;
        }
        // Moved links are interchangeable, because they have this audio. The
        // lowest goes first, so the same catalog always gives the same plan.
        let moved = local_by_hash(hash)
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| !claimed.contains(id) && left_over(id))
            .min();
        // A track DJ software already knows beats one it doesn't.
        if let Some(first) = moved {
            claimed.insert(first);
            plan.moved
                .push((first, track.remote_track_id, hash.to_owned()));
            continue;
        }
        if !only_moved {
            wanted.push(Wanted {
                download,
                old: None,
            });
        }
    }

    // The rest get a local copy if there is one, with all server tracks that
    // want the same audio looked at together.
    let mut by_hash: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, want) in wanted.iter().enumerate() {
        by_hash
            .entry(&want.download.audio_hash)
            .or_default()
            .push(index);
    }
    let mut given: HashMap<usize, TrackId> = HashMap::new();
    let mut unclear: HashSet<usize> = HashSet::new();
    for (hash, indexes) in by_hash {
        let mut indexes = indexes;
        let mut copies = local_by_hash(hash);
        copies.retain(|(id, _)| !claimed.contains(id) && !replaced.contains(id));
        // A file that took another's place on the server was mirrored under its
        // own name. Its link is free now, and goes to the track it replaced.
        let mut free: Vec<TrackId> = copies
            .iter()
            .map(|(id, _)| *id)
            .filter(&left_over)
            .collect();
        free.sort_unstable_by(|a, b| b.cmp(a));
        indexes.retain(|index| {
            let taken = wanted[*index].old.and_then(|_| free.pop());
            if let Some(copy) = taken {
                given.insert(*index, copy);
            }
            taken.is_none()
        });
        copies.retain(|(id, _)| !link_of.contains_key(id));
        let takers: Vec<&Wanted> = indexes.iter().map(|index| &wanted[*index]).collect();
        match share_out(&takers, &copies) {
            Some(shared) => {
                given.extend(shared.into_iter().map(|(at, copy)| (indexes[at], copy)));
            }
            None => unclear.extend(indexes),
        }
    }
    for (index, Wanted { download, old }) in wanted.into_iter().enumerate() {
        if unclear.contains(&index) {
            plan.unmatched.push(Unmatched {
                remote_track_id: download.remote_track_id,
                file_name: download.file_name,
                reason: "Several tracks on this Mac have this audio, so none was picked. Remove the duplicates, then mirror again.".to_owned(),
            });
            continue;
        }
        let (remote, hash) = (download.remote_track_id, download.audio_hash.clone());
        match (given.get(&index), old) {
            (Some(&copy), Some(old)) => {
                claimed.insert(copy);
                plan.replaced.push((old, copy, remote, hash));
            }
            (Some(&copy), None) => plan.link.push((copy, remote, hash)),
            (None, Some(old)) => plan.superseded.push((old, download)),
            (None, None) => plan.download.push(download),
        }
    }
    // A track whose link moves on is not gone.
    plan.gone.retain(|track| !claimed.contains(track));
    if !config.all_tracks {
        plan.missing_vibes = config
            .vibe_slugs
            .iter()
            .filter(|slug| !catalog.vibes.iter().any(|v| v.slug == **slug))
            .cloned()
            .collect();
    }
    plan
}

/// The chosen Vibes after the server's current names are taken into account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VibeChoice {
    pub slugs: Vec<String>,
    pub ids: BTreeMap<String, i64>,
}

/// Brings the chosen Vibes up to date with the server's catalog. The choice is
/// kept by slug, which changes when the Vibe is renamed there, and by the
/// server's ID, which doesn't:
///
/// - A slug with a known ID that the catalog has follows the ID to the Vibe's
///   current slug.
/// - Otherwise a slug the catalog has keeps its name, and its ID is remembered.
/// - Otherwise the server no longer has the Vibe. The slug stays chosen (and
///   [`MirrorPlan::missing_vibes`] says so) until the user takes it out.
///
/// Pure. Two chosen slugs that end up as one are chosen once.
#[must_use]
pub fn resolve_vibe_choice(
    slugs: &[String],
    ids: &BTreeMap<String, i64>,
    vibes: &[CatalogVibe],
) -> VibeChoice {
    let mut choice = VibeChoice::default();
    for slug in slugs {
        let known = ids.get(slug).copied();
        let followed = known.and_then(|id| vibes.iter().find(|v| v.remote_vibe_id == id));
        let by_name = || vibes.iter().find(|v| v.slug == *slug);
        let (slug, id) = match followed.or_else(by_name) {
            Some(vibe) => (vibe.slug.clone(), Some(vibe.remote_vibe_id)),
            None => (slug.clone(), known),
        };
        if choice.slugs.contains(&slug) {
            continue;
        }
        if let Some(id) = id {
            choice.ids.insert(slug.clone(), id);
        }
        choice.slugs.push(slug);
    }
    choice
}

/// What a pass starts from: the edits sent, and the plan.
#[derive(Debug)]
pub struct PreparedPass {
    pub edits_sent: u64,
    pub edits_rejected: u64,
    pub catalog: CatalogResponse,
    /// The choice as it is after the catalog is taken into account.
    pub config: MirrorConfig,
    pub plan: MirrorPlan,
}

/// Sends the edits made here, then fetches the catalog and plans from it. The
/// edits go first so that the catalog already has them: a Vibe renamed here is
/// renamed in the catalog the choice is then matched against.
pub fn prepare_pass(
    lib: &Library,
    host: &CompanionHost,
    client: &CompanionClient,
    config: &MirrorConfig,
) -> Result<PreparedPass, CompanionError> {
    let (sent, rejected) = crate::client::push_outbox(lib, host, client)?;
    let (catalog, config, plan) = fetch_and_plan(lib, client, config)?;
    Ok(PreparedPass {
        edits_sent: sent as u64,
        edits_rejected: rejected as u64,
        catalog,
        config,
        plan,
    })
}

/// Fetches the server's catalog, brings the chosen Vibes up to date with it
/// (saving them if a rename changed them), and plans a pass from it. Returns
/// the catalog, the choice as it is now, and the plan. Changes nothing else.
pub fn fetch_and_plan(
    lib: &Library,
    client: &CompanionClient,
    config: &MirrorConfig,
) -> Result<(CatalogResponse, MirrorConfig, MirrorPlan), CompanionError> {
    let catalog = client.fetch_catalog(0, None)?;
    let mut config = config.clone();
    // Also while everything is mirrored: the choice is there for when the user
    // goes back to it.
    let choice = resolve_vibe_choice(&config.vibe_slugs, &config.vibe_ids, &catalog.vibes);
    if choice.slugs != config.vibe_slugs || choice.ids != config.vibe_ids {
        lib.set_mirror_vibes(&config.host_id, &choice.slugs, &choice.ids)?;
        config.vibe_slugs = choice.slugs;
        config.vibe_ids = choice.ids;
    }
    let links = lib.mirror_links(&config.host_id)?;
    // Taking an error for "not here" would download tracks this Mac has.
    let failed = std::cell::RefCell::new(None);
    let plan = plan_mirror(&catalog, &links, &config, &|hash| {
        lib.mirror_candidates_with_hash(&config.host_id, hash)
            .unwrap_or_else(|err| {
                failed.replace(Some(err));
                Vec::new()
            })
    });
    match failed.into_inner() {
        Some(err) => Err(err.into()),
        None => Ok((catalog, config, plan)),
    }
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

/// Free bytes on the disk holding a folder, or `None` if unknown (then the
/// check is skipped).
pub type FreeSpace<'a> = &'a dyn Fn(&Path) -> Option<u64>;

/// Where a download goes until it is complete and checked.
fn part_of(root: &Path, job: &PlannedDownload) -> PathBuf {
    root.join(format!(".{}.part", job.audio_hash.replace([':', '/'], "_")))
}

/// Bytes still to come. A partial file from an earlier attempt counts.
fn bytes_needed(root: &Path, job: &PlannedDownload) -> u64 {
    let have = part_of(root, job).symlink_metadata().map_or(0, |m| m.len());
    job.file_size.saturating_sub(have)
}

fn has_room(free: Option<u64>, bytes: u64) -> bool {
    free.is_none_or(|free| free >= bytes.saturating_add(FREE_SPACE_MARGIN_BYTES))
}

/// Whether everything `plan` downloads into `root` fits on a disk with `free`
/// bytes left (`None` if unknown), with [`FREE_SPACE_MARGIN_BYTES`] to spare. A
/// pass that does not fit downloads nothing.
#[must_use]
pub fn plan_fits(plan: &MirrorPlan, root: &Path, free: Option<u64>) -> bool {
    let bytes = plan
        .superseded
        .iter()
        .map(|(_, job)| job)
        .chain(&plan.download)
        .map(|job| bytes_needed(root, job))
        .sum();
    bytes == 0 || has_room(free, bytes)
}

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
    roots: &ProtectedRoots,
    free_space: FreeSpace<'_>,
    ingest: &mut dyn FnMut(&Path) -> Result<TrackId, CompanionError>,
    on_progress: &dyn Fn(&MirrorProgress),
    cancel: &AtomicBool,
) -> Result<ServerMirrorReport, CompanionError> {
    let mut report = ServerMirrorReport {
        missing_vibes: plan.missing_vibes.clone(),
        ..ServerMirrorReport::default()
    };
    // The library stores the paths the system reports, and those differ from
    // what was typed if the folder is reached through a link.
    let root = check_mirror_folder(roots, Path::new(&config.root))?;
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
    // The link goes to the new server track and keeps its file and track.
    for (track, remote, hash) in &plan.moved {
        lib.link_mirror_track(
            &config.host_id,
            *track,
            *remote,
            Some(hash),
            MirrorState::Linked,
        )?;
        union_vibes(lib, *track, vibes_of(*remote), &server_vibes)?;
        report.moved += 1;
    }
    // Audio that replaced another's on the server, and is here already.
    for (old, new, remote, hash) in &plan.replaced {
        lib.supersede_mirror_track(&config.host_id, *old, *new, *remote, hash)?;
        union_vibes(lib, *new, vibes_of(*remote), &server_vibes)?;
        report.superseded += 1;
        report.linked += 1;
    }
    for track in &plan.gone {
        lib.set_mirror_state(*track, MirrorState::Gone)?;
        report.gone += 1;
    }
    for track in &plan.back {
        lib.set_mirror_state(*track, MirrorState::Linked)?;
    }

    let check_folder = || check_mirror_folder(roots, Path::new(&config.root));
    let jobs: Vec<(Option<TrackId>, &PlannedDownload)> = plan
        .superseded
        .iter()
        .map(|(old, d)| (Some(*old), d))
        .chain(plan.download.iter().map(|d| (None, d)))
        .collect();
    map_server_vibes(lib, &config.host_id, catalog)?;

    let total = jobs.len() as u64;
    let fits = |bytes: u64| has_room(free_space(root), bytes);
    if !plan_fits(plan, root, free_space(root)) {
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
        if !fits(bytes_needed(root, job)) {
            report.out_of_space = true;
            break;
        }
        // One file that can't be mirrored doesn't stop the others.
        match mirror_one(
            lib,
            client,
            config,
            root,
            roots,
            &part_of(root, job),
            old,
            job,
            ingest,
        ) {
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
            Err(err) => {
                report.failed.push(ServerMirrorFailure {
                    remote_track_id: job.remote_track_id,
                    file_name: job.file_name.clone(),
                    reason: err.to_string(),
                });
                // A server that is gone would fail every file that is left,
                // each after its own timeout, so the pass ends.
                if let Some(reason) = stop_reason(&err, &check_folder, &|| client.health()) {
                    report.stopped = Some(reason);
                    break;
                }
            }
        }
    }
    map_server_vibes(lib, &config.host_id, catalog)?;
    // Tell the server which catalog this Mac has seen, so that it can notice a
    // restored backup when the edits are sent next time. Not after a pass that
    // stopped early: it has seen the catalog, but did not act on all of it.
    if !report.cancelled && report.stopped.is_none() && !report.out_of_space {
        // The revision goes first, then its epoch, as `import_catalog` does:
        // a failure in between leaves a revision with the epoch before it.
        lib.update_companion_host_sync(&config.host_id, catalog.server_rev)?;
        if !catalog.catalog_epoch.is_empty() {
            lib.set_companion_host_epoch(&config.host_id, &catalog.catalog_epoch)?;
        }
    }
    on_progress(&MirrorProgress {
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
#[allow(clippy::too_many_arguments)]
fn mirror_one(
    lib: &Library,
    client: &CompanionClient,
    config: &MirrorConfig,
    root: &Path,
    roots: &ProtectedRoots,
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
        None => download_one(client, root, roots, part, job)?,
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
            music_map_at: None,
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
            vibe_ids: BTreeMap::new(),
        }
    }

    fn vibe(id: i64, slug: &str) -> CatalogVibe {
        CatalogVibe {
            remote_vibe_id: id,
            path: slug.to_owned(),
            slug: slug.to_owned(),
            created_at: 0,
        }
    }

    /// Local tracks whose files are named after their IDs.
    fn copies(ids: &[i64]) -> Vec<(TrackId, String)> {
        ids.iter()
            .map(|id| (TrackId(*id), format!("{id}.flac")))
            .collect()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(ToString::to_string).collect()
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
        let plan = plan_mirror(&catalog, &[], &all(), &|_| copies(&[7]));
        assert_eq!(plan.link.len(), 1);
        assert_eq!(plan.download.len(), 1, "the second has no local track left");
    }

    /// One scenario of the moved-file rules: the links, the server's tracks as
    /// `(remote id, audio hash, flagged missing)`, and the local tracks the
    /// lookup finds per hash.
    struct Moves {
        name: &'static str,
        /// Only the Vibe `dubs` is mirrored, and the server's tracks are not in it.
        outside_scope: bool,
        links: Vec<MirrorLink>,
        server: Vec<(i64, &'static str, bool)>,
        local: Vec<(&'static str, Vec<i64>)>,
        /// `(local track, new server track)`.
        moved: Vec<(i64, i64)>,
        gone: Vec<i64>,
        /// Server tracks to download.
        download: Vec<i64>,
        /// `(local track, server track)` linked without moving.
        link: Vec<(i64, i64)>,
        unmatched: usize,
        already: u64,
    }

    #[test]
    fn a_track_the_server_moved_is_linked_to_its_new_id_without_a_download() {
        let cases = vec![
            Moves {
                outside_scope: false,
                name: "a linked track whose server track vanished and came back under a new ID",
                links: vec![link(10, 1, "h1", MirrorState::Linked)],
                server: vec![(2, "h1", false)],
                local: vec![("h1", vec![10])],
                moved: vec![(10, 2)],
                gone: vec![],
                download: vec![],
                link: vec![],
                unmatched: 0,
                already: 0,
            },
            Moves {
                outside_scope: false,
                name: "a link that was gone from an earlier pass",
                links: vec![link(10, 1, "h1", MirrorState::Gone)],
                server: vec![(2, "h1", false)],
                local: vec![("h1", vec![10])],
                moved: vec![(10, 2)],
                gone: vec![],
                download: vec![],
                link: vec![],
                unmatched: 0,
                already: 0,
            },
            Moves {
                outside_scope: false,
                name: "the server only flags the old track missing",
                links: vec![link(10, 1, "h1", MirrorState::Linked)],
                server: vec![(1, "h1", true), (2, "h1", false)],
                local: vec![("h1", vec![10])],
                moved: vec![(10, 2)],
                gone: vec![],
                download: vec![],
                link: vec![],
                unmatched: 0,
                already: 0,
            },
            Moves {
                outside_scope: false,
                name: "a copy on the server while the original is still there is a new track",
                links: vec![link(10, 1, "h1", MirrorState::Linked)],
                server: vec![(1, "h1", false), (2, "h1", false)],
                local: vec![("h1", vec![10])],
                moved: vec![],
                gone: vec![],
                download: vec![2],
                link: vec![],
                unmatched: 0,
                already: 1,
            },
            Moves {
                outside_scope: false,
                name: "a moved link beats an unlinked track with the same audio",
                links: vec![link(10, 1, "h1", MirrorState::Linked)],
                server: vec![(2, "h1", false)],
                local: vec![("h1", vec![9, 10])],
                moved: vec![(10, 2)],
                gone: vec![],
                download: vec![],
                link: vec![],
                unmatched: 0,
                already: 0,
            },
            Moves {
                outside_scope: false,
                name: "moved links with one audio go in a fixed order and are used once",
                links: vec![
                    link(10, 1, "h1", MirrorState::Gone),
                    link(11, 3, "h1", MirrorState::Linked),
                ],
                server: vec![(4, "h1", false), (2, "h1", false)],
                // The lookup's order must not matter.
                local: vec![("h1", vec![11, 10])],
                moved: vec![(10, 4), (11, 2)],
                gone: vec![],
                download: vec![],
                link: vec![],
                unmatched: 0,
                already: 0,
            },
            Moves {
                outside_scope: false,
                name: "more server tracks than moved links: the rest download",
                links: vec![link(10, 1, "h1", MirrorState::Gone)],
                server: vec![(2, "h1", false), (3, "h1", false)],
                local: vec![("h1", vec![10])],
                moved: vec![(10, 2)],
                gone: vec![],
                download: vec![3],
                link: vec![],
                unmatched: 0,
                already: 0,
            },
            Moves {
                outside_scope: false,
                name: "tracks that were never linked are still left for the user",
                links: vec![],
                server: vec![(2, "h1", false)],
                local: vec![("h1", vec![8, 9])],
                moved: vec![],
                gone: vec![],
                download: vec![],
                link: vec![],
                unmatched: 1,
                already: 0,
            },
            Moves {
                outside_scope: false,
                name: "a replaced (superseded) file is never matched",
                links: vec![link(10, 1, "h1", MirrorState::Superseded)],
                server: vec![(2, "h1", false)],
                local: vec![("h1", vec![10])],
                moved: vec![],
                gone: vec![],
                download: vec![2],
                link: vec![],
                unmatched: 0,
                already: 0,
            },
            Moves {
                outside_scope: false,
                name: "a track that came back under its own ID is not moved",
                links: vec![link(10, 1, "h1", MirrorState::Gone)],
                server: vec![(1, "h1", false)],
                local: vec![("h1", vec![10])],
                moved: vec![],
                gone: vec![],
                download: vec![],
                link: vec![],
                unmatched: 0,
                already: 1,
            },
            Moves {
                outside_scope: true,
                name: "a moved file has lost its Vibes on the server, and is followed anyway",
                links: vec![link(10, 1, "h1", MirrorState::Linked)],
                server: vec![(2, "h1", false)],
                local: vec![("h1", vec![10])],
                moved: vec![(10, 2)],
                gone: vec![],
                download: vec![],
                link: vec![],
                unmatched: 0,
                already: 0,
            },
            Moves {
                outside_scope: true,
                name: "outside the choice nothing is downloaded, linked, or left for the user",
                links: vec![link(10, 1, "h1", MirrorState::Linked)],
                server: vec![(2, "h2", false), (3, "h3", false), (4, "h4", false)],
                local: vec![("h2", vec![7]), ("h3", vec![8, 9])],
                moved: vec![],
                gone: vec![10],
                download: vec![],
                link: vec![],
                unmatched: 0,
                already: 0,
            },
            Moves {
                outside_scope: false,
                name: "an unlinked track with the audio is linked as before",
                links: vec![link(10, 1, "h9", MirrorState::Linked)],
                server: vec![(1, "h9", false), (2, "h1", false)],
                local: vec![("h1", vec![8])],
                moved: vec![],
                gone: vec![],
                download: vec![],
                link: vec![(8, 2)],
                unmatched: 0,
                already: 1,
            },
        ];
        for case in cases {
            let server: Vec<CatalogTrack> = case
                .server
                .iter()
                .map(|(id, hash, missing)| remote(*id, Some(hash), *missing, &["other"]))
                .collect();
            let config = if case.outside_scope {
                MirrorConfig {
                    all_tracks: false,
                    vibe_slugs: strings(&["dubs"]),
                    ..all()
                }
            } else {
                all()
            };
            let plan = plan_mirror(&catalog(server), &case.links, &config, &|hash| {
                case.local
                    .iter()
                    .find(|(h, _)| *h == hash)
                    .map_or_default(|(_, ids)| copies(ids))
            });
            let name = case.name;
            let ids = |plan: &[(TrackId, i64, String)]| -> Vec<(i64, i64)> {
                plan.iter().map(|(t, r, _)| (t.0, *r)).collect()
            };
            assert_eq!(ids(&plan.moved), case.moved, "{name}: moved");
            assert_eq!(ids(&plan.link), case.link, "{name}: link");
            assert_eq!(
                plan.gone.iter().map(|t| t.0).collect::<Vec<_>>(),
                case.gone,
                "{name}: gone"
            );
            assert_eq!(
                plan.download
                    .iter()
                    .map(|d| d.remote_track_id)
                    .collect::<Vec<_>>(),
                case.download,
                "{name}: download"
            );
            assert_eq!(plan.unmatched.len(), case.unmatched, "{name}: unmatched");
            assert_eq!(plan.already, case.already, "{name}: already");
        }
    }

    #[test]
    fn copies_on_the_mac_are_shared_out_only_if_every_one_is_used() {
        let plan = |server: &[i64], local: &[i64]| {
            let tracks = server
                .iter()
                .map(|id| remote(*id, Some("h"), false, &[]))
                .collect();
            let plan = plan_mirror(&catalog(tracks), &[], &all(), &|_| copies(local));
            (
                plan.link.iter().map(|(t, r, _)| (t.0, *r)).collect(),
                plan.download
                    .iter()
                    .map(|d| d.remote_track_id)
                    .collect::<Vec<_>>(),
                plan.unmatched.len(),
            )
        };
        let none: Vec<(i64, i64)> = Vec::new();
        // As many copies as server tracks, each with a file of its own name.
        assert_eq!(plan(&[1, 2], &[2, 1]), (vec![(1, 1), (2, 2)], vec![], 0));
        // Names that say nothing: lowest first. Named ones are not taken.
        assert_eq!(
            plan(&[1, 2, 3], &[9, 2, 8]),
            (vec![(9, 1), (2, 2), (8, 3)], vec![], 0)
        );
        assert_eq!(
            plan(&[1, 2, 3], &[2, 9]),
            (vec![(9, 1), (2, 2)], vec![3], 0)
        );
        // One copy too many: which to leave out is for the user to say.
        assert_eq!(plan(&[1, 2], &[7, 8, 9]), (none, vec![], 2));
    }

    #[test]
    fn audio_the_server_replaced_with_one_the_mac_has_needs_no_download() {
        let links = [
            link(10, 1, "old", MirrorState::Linked),
            link(11, 2, "new", MirrorState::Linked),
        ];
        let local = |hash: &str| match hash {
            "old" => copies(&[10]),
            _ => copies(&[11, 12]),
        };
        let expected = |new: i64| vec![(TrackId(10), TrackId(new), 1, "new".to_owned())];
        // The Mac's own copy of the new audio, while track 2 is still there.
        let server = catalog(vec![
            remote(1, Some("new"), false, &[]),
            remote(2, Some("new"), false, &[]),
        ]);
        let plan = plan_mirror(&server, &links, &all(), &local);
        assert_eq!((plan.replaced, plan.already), (expected(12), 1));
        assert!(plan.superseded.is_empty() && plan.gone.is_empty());
        // Track 2's file was moved over track 1's: its copy is the new audio.
        let server = catalog(vec![remote(1, Some("new"), false, &[])]);
        let plan = plan_mirror(&server, &links, &all(), &local);
        assert_eq!(plan.replaced, expected(11));
        assert!(plan.superseded.is_empty() && plan.gone.is_empty());
        // A copy that is another server track's does not count.
        let plan = plan_mirror(
            &catalog(vec![
                remote(1, Some("new"), false, &[]),
                remote(2, Some("new"), false, &[]),
            ]),
            &links,
            &all(),
            &|_| copies(&[11]),
        );
        assert_eq!((plan.replaced.len(), plan.superseded.len()), (0, 1));
    }

    #[test]
    fn a_plan_fits_with_room_to_spare_and_counts_what_is_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = catalog(vec![remote(1, Some("h"), false, &[])]);
        let plan = plan_mirror(&server, &[], &all(), &|_| Vec::new());
        let fits = |free| plan_fits(&plan, dir.path(), free);
        assert!(fits(None) && fits(Some(FREE_SPACE_MARGIN_BYTES + 10)));
        assert!(!fits(Some(FREE_SPACE_MARGIN_BYTES + 9)));
        std::fs::write(dir.path().join(".h.part"), b"123").expect("partial");
        assert!(fits(Some(FREE_SPACE_MARGIN_BYTES + 7)));
        assert!(plan_fits(&MirrorPlan::default(), dir.path(), Some(0)));
    }

    #[test]
    fn a_chosen_track_gets_a_moved_link_before_one_outside_the_choice() {
        let config = MirrorConfig {
            all_tracks: false,
            vibe_slugs: strings(&["dubs"]),
            ..all()
        };
        let server = catalog(vec![
            remote(2, Some("h1"), false, &[]),
            remote(3, Some("h1"), false, &["dubs"]),
        ]);
        let links = [link(10, 1, "h1", MirrorState::Linked)];
        let plan = plan_mirror(&server, &links, &config, &|_| copies(&[10]));
        assert_eq!(plan.moved, [(TrackId(10), 3, "h1".to_owned())]);
        assert!(plan.download.is_empty(), "{:?}", plan.download);
    }

    #[test]
    fn a_chosen_vibe_the_server_does_not_have_is_in_the_plan() {
        let mut server = catalog(vec![]);
        server.vibes = vec![vibe(1, "rollers")];
        let config = MirrorConfig {
            all_tracks: false,
            vibe_slugs: strings(&["dubs", "rollers"]),
            ..all()
        };
        let plan = plan_mirror(&server, &[], &config, &|_| Vec::new());
        assert_eq!(plan.missing_vibes, ["dubs"]);
        let everything = plan_mirror(&server, &[], &all(), &|_| Vec::new());
        assert!(everything.missing_vibes.is_empty());
    }

    #[test]
    fn a_chosen_vibe_follows_the_server_through_renames_and_deletes() {
        // (name, chosen, known IDs, the server's Vibes, chosen after, IDs after)
        type Case = (
            &'static str,
            Vec<&'static str>,
            Vec<(&'static str, i64)>,
            Vec<(i64, &'static str)>,
            Vec<&'static str>,
            Vec<(&'static str, i64)>,
        );
        let ids = |pairs: &[(&str, i64)]| -> BTreeMap<String, i64> {
            pairs.iter().map(|(s, i)| ((*s).to_owned(), *i)).collect()
        };
        let cases: Vec<Case> = vec![
            (
                "nothing changed",
                vec!["dubs"],
                vec![("dubs", 1)],
                vec![(1, "dubs")],
                vec!["dubs"],
                vec![("dubs", 1)],
            ),
            (
                "a rename on the server",
                vec!["dubs", "deep"],
                vec![("dubs", 1), ("deep", 2)],
                vec![(1, "rollers"), (2, "deep")],
                vec!["rollers", "deep"],
                vec![("rollers", 1), ("deep", 2)],
            ),
            (
                "two Vibes that swapped names",
                vec!["dubs", "rollers"],
                vec![("dubs", 1), ("rollers", 2)],
                vec![(1, "rollers"), (2, "dubs")],
                vec!["rollers", "dubs"],
                vec![("rollers", 1), ("dubs", 2)],
            ),
            (
                "a Vibe that was deleted stays chosen, and keeps its ID",
                vec!["dubs", "deep"],
                vec![("dubs", 1), ("deep", 2)],
                vec![(2, "deep")],
                vec!["dubs", "deep"],
                vec![("dubs", 1), ("deep", 2)],
            ),
            (
                "a choice whose ID is not known yet gets it",
                vec!["dubs"],
                vec![],
                vec![(1, "dubs"), (2, "deep")],
                vec!["dubs"],
                vec![("dubs", 1)],
            ),
            (
                "a choice with no ID that the server doesn't have",
                vec!["dubs"],
                vec![],
                vec![(2, "deep")],
                vec!["dubs"],
                vec![],
            ),
            (
                "a deleted Vibe made again under the same name is the same choice",
                vec!["dubs"],
                vec![("dubs", 1)],
                vec![(5, "dubs")],
                vec!["dubs"],
                vec![("dubs", 5)],
            ),
            (
                "two choices that become one are chosen once",
                vec!["dubs", "rollers"],
                vec![("dubs", 1)],
                vec![(1, "rollers")],
                vec!["rollers"],
                vec![("rollers", 1)],
            ),
        ];
        for (name, chosen, known, server, after, ids_after) in cases {
            let vibes: Vec<CatalogVibe> = server.iter().map(|(id, slug)| vibe(*id, slug)).collect();
            let choice = resolve_vibe_choice(&strings(&chosen), &ids(&known), &vibes);
            assert_eq!(choice.slugs, strings(&after), "{name}: slugs");
            assert_eq!(choice.ids, ids(&ids_after), "{name}: IDs");
        }
    }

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
                host_id: "h".to_owned(),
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
            stop(&CompanionError::TrackNotFound(1), &folder_ok, &health_down),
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
