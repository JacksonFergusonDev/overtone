//! Pure mirror planning, Vibe choice resolution, and pass preparation.

use std::collections::{BTreeMap, HashMap, HashSet};

use overtone_library::{CompanionHost, Library, MirrorConfig, MirrorLink, MirrorState};
use overtone_model::{RemoteTrackId, RemoteVibeId, TrackId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::fs::safe_file_name;
use crate::CompanionError;
use crate::client::CompanionClient;
use crate::protocol::{CatalogResponse, CatalogTrack, CatalogVibe};

/// A server track to download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlannedDownload {
    pub remote_track_id: RemoteTrackId,
    pub file_name: String,
    pub file_size: u64,
    /// The audio hash the downloaded file must have.
    pub audio_hash: String,
}

/// A server track that was not linked or downloaded, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Unmatched {
    pub remote_track_id: RemoteTrackId,
    pub file_name: String,
    pub reason: String,
}

/// What a mirror pass would do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorPlan {
    /// Local tracks that already are the server's track: `(local track, server track, audio hash)`.
    pub link: Vec<(TrackId, RemoteTrackId, String)>,
    /// Linked tracks whose server track went away and came back under a new ID
    /// with the same audio, which is what moving a file on the server does:
    /// `(local track, new server track, audio hash)`. The link is pointed at
    /// the new ID. No download, and the file and the local track stay.
    pub moved: Vec<(TrackId, RemoteTrackId, String)>,
    /// Server tracks not on this Mac yet.
    pub download: Vec<PlannedDownload>,
    /// Server tracks whose audio changed: download the new audio as a new file,
    /// then flag the old track (the `TrackId`) superseded.
    pub superseded: Vec<(TrackId, PlannedDownload)>,
    /// Server tracks whose audio changed to one this Mac has already: `(old local
    /// track, local track with the new audio, server track, audio hash)`. The
    /// link goes to the second and the first is flagged superseded. No download.
    pub replaced: Vec<(TrackId, TrackId, RemoteTrackId, String)>,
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
    let current: HashMap<RemoteTrackId, &MirrorLink> = links
        .iter()
        .filter(|link| link.state != MirrorState::Superseded)
        .map(|link| (link.remote_track_id, link))
        .collect();
    let on_server: HashMap<RemoteTrackId, &CatalogTrack> = catalog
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
    pub ids: BTreeMap<String, RemoteVibeId>,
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
    ids: &BTreeMap<String, RemoteVibeId>,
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

#[cfg(test)]
mod tests {
    use overtone_model::{AudioProperties, HostId, TrackTags};

    use super::*;

    fn remote(id: i64, hash: Option<&str>, missing: bool, vibes: &[&str]) -> CatalogTrack {
        CatalogTrack {
            remote_track_id: RemoteTrackId(id),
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
            host_id: HostId::new("h"),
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
            remote_track_id: RemoteTrackId(remote),
            remote_audio_hash: Some(hash.to_owned()),
            state,
            linked_at: 0,
        }
    }

    fn all() -> MirrorConfig {
        MirrorConfig {
            host_id: HostId::new("h"),
            root: "/m".to_owned(),
            all_tracks: true,
            vibe_slugs: Vec::new(),
            vibe_ids: BTreeMap::new(),
        }
    }

    fn vibe(id: i64, slug: &str) -> CatalogVibe {
        CatalogVibe {
            remote_vibe_id: RemoteVibeId(id),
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
            let ids = |plan: &[(TrackId, RemoteTrackId, String)]| -> Vec<(i64, i64)> {
                plan.iter().map(|(t, r, _)| (t.0, r.0)).collect()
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
                    .map(|d| d.remote_track_id.0)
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
                plan.link.iter().map(|(t, r, _)| (t.0, r.0)).collect(),
                plan.download
                    .iter()
                    .map(|d| d.remote_track_id.0)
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
        let expected = |new: i64| {
            vec![(
                TrackId(10),
                TrackId(new),
                RemoteTrackId(1),
                "new".to_owned(),
            )]
        };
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
        assert_eq!(
            plan.moved,
            [(TrackId(10), RemoteTrackId(3), "h1".to_owned())]
        );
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
        let ids = |pairs: &[(&str, i64)]| -> BTreeMap<String, RemoteVibeId> {
            pairs
                .iter()
                .map(|(s, i)| ((*s).to_owned(), RemoteVibeId(*i)))
                .collect()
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
}
