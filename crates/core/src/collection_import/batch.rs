//! Combine source-specific decisions into a single approved catalog change.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use overtone_library::{Library, StoredFileState, UpsertOutcome};
use overtone_model::{TrackId, Vibe, VibeId, VibePath};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use tempfile::Builder;

use crate::CoreError;
use crate::scan::{FoundFile, ScanFailure, is_readable, read_file};

use super::snapshot::{CollectionScan, REKORDBOX_PREFIX, ScannedGroup, Snapshot, source_key};
use super::vibe_matching::{GroupMembers, VibeTargets};
use super::{
    CollectionBatchPreview, CollectionImportResult, CollectionPlan, CollectionSource, Destination,
    EarlierExport, FolderAction, PlaylistAction, PlaylistGroup, PlaylistMatch, PlaylistMatchBasis,
    PlaylistPreview, PlaylistRules, Profile, by_id, fail, needs_read, plan_from,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
struct PlaylistProfile {
    /// Mapped groups always name an existing vibe here, so they follow it when
    /// it is renamed or moved.
    rules: PlaylistRules,
    members: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SavedProfile {
    Folder(Profile),
    Playlist(PlaylistProfile),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SourceProfile {
    key: String,
    /// The earlier source whose saved rules and history move to `key`.
    replaces: Option<String>,
    raw: Option<String>,
    next: SavedProfile,
    destinations: BTreeMap<String, Destination>,
}

impl SourceProfile {
    fn encode(
        &self,
        mut resolve: impl FnMut(&Destination) -> Option<VibeId>,
    ) -> Result<String, CoreError> {
        let resolved = self
            .destinations
            .iter()
            .filter_map(|(key, destination)| Some((key.clone(), resolve(destination)?)));
        match self.next.clone() {
            SavedProfile::Folder(mut profile) => {
                profile.destinations.extend(resolved);
                serde_json::to_string(&profile)
            }
            SavedProfile::Playlist(mut profile) => {
                let groups = &mut profile.rules.groups;
                resolved.for_each(|(key, vibe_id)| {
                    groups.insert(key, PlaylistAction::Existing { vibe_id });
                });
                // The remaining ones belong to groups that are gone.
                groups.retain(|_, action| {
                    !matches!(
                        action,
                        PlaylistAction::Folder { .. } | PlaylistAction::New { .. }
                    )
                });
                serde_json::to_string(&profile)
            }
        }
        .map_err(|err| fail(format!("Couldn't save the collection rules. {err}")))
    }

    fn unchanged(&self) -> Result<bool, CoreError> {
        if self.replaces.is_some() || self.destinations.values().any(|dest| dest.id.is_none()) {
            return Ok(false);
        }
        Ok(self.raw.as_deref() == Some(self.encode(|dest| dest.id)?.as_str()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Contribution {
    source: usize,
    group: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Assignment {
    destination: Destination,
    sources: BTreeSet<Contribution>,
    add: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BatchFile {
    file: FoundFile,
    stored: Option<StoredFileState>,
    assignments: BTreeMap<String, Assignment>,
}

impl BatchFile {
    fn needs_read(&self) -> bool {
        needs_read(&self.file, self.stored.as_ref())
    }

    fn may_be_assigned(&self) -> bool {
        self.stored.is_some() && !self.assignments.is_empty()
    }

    fn add(&mut self, destination: &Destination, source: usize, group: &str) {
        self.assignments
            .entry(destination.path.slug())
            .or_insert_with(|| Assignment {
                destination: destination.clone(),
                sources: BTreeSet::new(),
                add: false,
            })
            .sources
            .insert(Contribution {
                source,
                group: group.to_owned(),
            });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionBatchPlan {
    pub preview: CollectionBatchPreview,
    profiles: Vec<SourceProfile>,
    files: BTreeMap<String, BatchFile>,
}

#[derive(Debug, Default, Serialize, ts_rs::TS)]
#[ts(export)]
pub struct CollectionStats {
    pub tracks: usize,
    pub bytes: u64,
    pub extensions: BTreeMap<String, usize>,
    pub sampled: usize,
    pub unreadable: usize,
    pub formats: BTreeMap<String, usize>,
    pub sample_rates: BTreeMap<u32, usize>,
    pub bitrate_min_kbps: Option<u32>,
    pub bitrate_max_kbps: Option<u32>,
    pub bitrate_average_kbps: Option<f64>,
}

impl CollectionBatchPlan {
    /// Exact totals and a bounded sample spread across the sorted source paths.
    pub fn stats(&self) -> CollectionStats {
        const MAX_SAMPLE: usize = 64;
        let tracks = self.files.len();
        let sampled = tracks.min(MAX_SAMPLE);
        let mut stats = CollectionStats {
            tracks,
            sampled,
            ..CollectionStats::default()
        };
        let mut bitrate_sum = 0.0;
        let mut bitrate_count = 0.0;
        let mut sample = 0;
        for (index, entry) in self.files.values().enumerate() {
            stats.bytes = stats.bytes.saturating_add(entry.file.file_size);
            let path = Path::new(&entry.file.path);
            if let Some(extension) = path.extension().and_then(|ext| ext.to_str()) {
                *stats
                    .extensions
                    .entry(extension.to_ascii_lowercase())
                    .or_default() += 1;
            }
            if sample >= sampled || index != sample * tracks / sampled {
                continue;
            }
            sample += 1;
            let Ok(properties) = overtone_audio::tags::read_audio_properties(path) else {
                stats.unreadable += 1;
                continue;
            };
            if let Some(format) = properties.format {
                *stats.formats.entry(format.as_str().to_owned()).or_default() += 1;
            }
            if let Some(rate) = properties.sample_rate_hz {
                *stats.sample_rates.entry(rate).or_default() += 1;
            }
            if let Some(bitrate) = properties.bitrate_kbps {
                stats.bitrate_min_kbps =
                    Some(stats.bitrate_min_kbps.map_or(bitrate, |v| v.min(bitrate)));
                stats.bitrate_max_kbps =
                    Some(stats.bitrate_max_kbps.map_or(bitrate, |v| v.max(bitrate)));
                bitrate_sum += f64::from(bitrate);
                bitrate_count += 1.0;
            }
        }
        if bitrate_count > 0.0 {
            stats.bitrate_average_kbps = Some(bitrate_sum / bitrate_count);
        }
        stats
    }
}

pub fn plan_collection_batch(
    library: &Library,
    sources: Vec<CollectionSource>,
    combine_folders: Vec<VibePath>,
) -> Result<CollectionBatchPlan, CoreError> {
    CollectionScan::default().plan(library, sources, combine_folders, false)
}

fn folder_profile(plan: &CollectionPlan) -> SourceProfile {
    let destinations = plan
        .preview
        .folders
        .iter()
        .filter_map(|folder| {
            let path = folder.destination.clone()?;
            matches!(
                folder.action,
                FolderAction::Vibe { .. } | FolderAction::Existing { .. }
            )
            .then(|| {
                (
                    folder.relative.clone(),
                    Destination {
                        path,
                        id: folder.existing,
                    },
                )
            })
        })
        .collect();
    SourceProfile {
        key: plan.preview.root.clone(),
        replaces: None,
        raw: plan.raw_profile.clone(),
        next: SavedProfile::Folder(Profile {
            rules: plan.preview.rules.clone(),
            destinations: BTreeMap::new(),
            paths: plan
                .files
                .iter()
                .map(|entry| entry.source.path.clone())
                .collect(),
        }),
        destinations,
    }
}

/// A crate or playlist during planning, less any files the library is still
/// waiting to receive.
struct PlannedGroup<'a> {
    scanned: &'a ScannedGroup,
    label: String,
    suggested: String,
    files: Vec<&'a FoundFile>,
    unavailable: Vec<ScanFailure>,
    destination: Option<Destination>,
}

struct PlannedPlaylists<'a> {
    index: usize,
    app: &'static str,
    key: String,
    replaces: Option<String>,
    raw: Option<String>,
    prior: PlaylistProfile,
    rules: PlaylistRules,
    groups: Vec<PlannedGroup<'a>>,
    preview: PlaylistPreview,
}

fn decode_playlists(raw: &str) -> Result<PlaylistProfile, CoreError> {
    serde_json::from_str(raw)
        .map_err(|err| fail(format!("Couldn't read the saved playlist rules. {err}")))
}

/// The earlier exports that the selected ones continue from. Each saved import
/// moves to its successor, so only one export can take it over.
fn continued_exports(
    library: &Library,
    sources: &[CollectionSource],
) -> Result<HashSet<String>, CoreError> {
    let mut continued = HashSet::new();
    for source in sources {
        let CollectionSource::Rekordbox {
            replaces: Some(path),
            ..
        } = source
        else {
            continue;
        };
        // An export with rules of its own no longer continues from another.
        if library.collection_profile(&source_key(source))?.is_none()
            && !continued.insert(format!("{REKORDBOX_PREFIX}{path}"))
        {
            return Err(fail(format!(
                "Only one Rekordbox export can continue from {path}. Remove the others."
            )));
        }
    }
    Ok(continued)
}

/// Saved exports that share playlists with this one, closest first. A new
/// export often has a new file name, which would otherwise start over.
fn earlier_exports(
    library: &Library,
    groups: &[ScannedGroup],
    selected: &HashSet<String>,
    continued: &HashSet<String>,
) -> Result<Vec<EarlierExport>, CoreError> {
    let mut found = Vec::new();
    for (key, raw) in library.collection_profiles_like(REKORDBOX_PREFIX)? {
        if selected.contains(&key) || continued.contains(&key) {
            continue;
        }
        let saved = decode_playlists(&raw)?.rules.groups;
        let playlists = groups
            .iter()
            .filter(|group| saved.contains_key(&group.key))
            .count();
        if playlists > 0 {
            found.push(EarlierExport {
                path: key[REKORDBOX_PREFIX.len()..].to_owned(),
                playlists,
            });
        }
    }
    found.sort_by(|a, b| {
        b.playlists
            .cmp(&a.playlists)
            .then_with(|| a.path.cmp(&b.path))
    });
    found.truncate(3);
    Ok(found)
}

fn load_playlists<'a>(
    library: &Library,
    index: usize,
    source: &mut CollectionSource,
    (groups, notices): (&'a [ScannedGroup], &[String]),
    waiting: &HashSet<String>,
    selected: &HashSet<String>,
    continued: &HashSet<String>,
) -> Result<PlannedPlaylists<'a>, CoreError> {
    let key = source_key(source);
    let mut raw = library.collection_profile(&key)?;
    let mut replaces = None;
    let mut earlier = Vec::new();
    let (app, rules) = match source {
        CollectionSource::Folder { .. } => unreachable!("expected a DJ source"),
        CollectionSource::Serato { rules, .. } => ("Serato", rules),
        CollectionSource::Rekordbox {
            rules,
            replaces: chosen,
            ..
        } => {
            // Once this export has rules of its own, they are the newer ones.
            if raw.is_some() {
                *chosen = None;
            }
            if let Some(path) = chosen {
                let old = format!("{REKORDBOX_PREFIX}{path}");
                if selected.contains(&old) {
                    return Err(fail(
                        "Remove the earlier Rekordbox export before continuing from it.",
                    ));
                }
                raw = library.collection_profile(&old)?;
                if raw.is_none() {
                    return Err(fail(format!("No saved import was found for {path}.")));
                }
                replaces = Some(old);
            } else if raw.is_none() {
                earlier = earlier_exports(library, groups, selected, continued)?;
            }
            ("Rekordbox", rules)
        }
    };
    let prior = raw
        .as_deref()
        .map(decode_playlists)
        .transpose()?
        .unwrap_or_default();
    let rules = rules.get_or_insert_with(|| prior.rules.clone()).clone();
    let groups = groups
        .iter()
        .map(|scanned| {
            let mut unavailable = scanned.unavailable.clone();
            let mut files = Vec::new();
            for file in scanned.files.values() {
                if waiting.contains(&file.path) {
                    unavailable.push(ScanFailure::new(
                        Path::new(&file.path),
                        "conversion output is awaiting relocation",
                    ));
                } else {
                    files.push(file);
                }
            }
            PlannedGroup {
                label: scanned.labels.join(" / "),
                suggested: scanned
                    .labels
                    .iter()
                    .map(|label| VibePath::normalize_import_label(label))
                    .collect::<Vec<_>>()
                    .join("/"),
                scanned,
                files,
                unavailable,
                destination: None,
            }
        })
        .collect();
    Ok(PlannedPlaylists {
        index,
        app,
        key,
        replaces,
        raw,
        prior,
        rules,
        groups,
        preview: PlaylistPreview {
            groups: Vec::new(),
            issues: Vec::new(),
            notices: notices.to_vec(),
            earlier_exports: earlier,
        },
    })
}

fn playlist_destination(
    action: Option<&PlaylistAction>,
    vibes: &HashMap<VibeId, Vibe>,
    targets: &VibeTargets<'_>,
) -> Result<Option<Destination>, String> {
    match action {
        None | Some(PlaylistAction::Ignore | PlaylistAction::IndexOnly) => Ok(None),
        Some(PlaylistAction::Existing { vibe_id }) => by_id(vibes, *vibe_id).map(Some),
        Some(PlaylistAction::Folder { root, relative }) => targets
            .folder(root, relative)
            .map(Some)
            .ok_or_else(|| "Choose a folder that maps to a vibe.".to_owned()),
        Some(PlaylistAction::New { path }) => {
            let path = VibePath::parse(path).map_err(|err| err.to_string())?;
            if targets.contains(&path) {
                return Err(format!(
                    "{path} is already a vibe or a folder's destination. Choose it directly or enter another name."
                ));
            }
            Ok(Some(Destination { path, id: None }))
        }
    }
}

/// Suggest a vibe for each group the DJ hasn't decided on yet.
fn suggest_vibes(
    playlists: &[PlannedPlaylists<'_>],
    members: &[Vec<GroupMembers<'_>>],
    targets: &VibeTargets<'_>,
) -> HashMap<(usize, usize), PlaylistMatch> {
    let mut suggestions = HashMap::new();
    let mut unmatched = Vec::new();
    for (source, playlist) in playlists.iter().enumerate() {
        for (place, group) in playlist.groups.iter().enumerate() {
            let scanned = group.scanned;
            if scanned.exported
                || group.files.is_empty()
                || playlist.rules.groups.contains_key(&scanned.key)
            {
                continue;
            }
            let found = targets.suggest(&members[source][place]);
            if found
                .as_ref()
                .is_none_or(|found| found.basis == PlaylistMatchBasis::Tracks)
            {
                unmatched.push((source, place));
            }
            if let Some(found) = found {
                suggestions.insert((source, place), found);
            }
        }
    }
    let candidates: Vec<_> = unmatched
        .iter()
        .map(|&(source, place)| &members[source][place])
        .collect();
    for (index, found) in targets.pair(&candidates) {
        suggestions.insert(unmatched[index], found);
    }
    suggestions
}

/// Fill in each source's preview and add its approved tracks to `files`.
fn plan_playlists(
    mut playlists: Vec<PlannedPlaylists<'_>>,
    folders: &[(usize, CollectionPlan)],
    catalog: &Catalog,
    files: &mut BTreeMap<String, BatchFile>,
) -> Vec<(usize, PlaylistPreview, SourceProfile)> {
    let mut targets = VibeTargets::default();
    targets.add_vibes(
        catalog.vibes.values(),
        catalog
            .states
            .values()
            .filter(|state| state.missing_since.is_none())
            .flat_map(|state| {
                let vibes = catalog.memberships.get(&state.id);
                vibes
                    .into_iter()
                    .flatten()
                    .map(|&vibe| (state.path.as_str(), vibe))
            }),
    );
    for (_, folder) in folders {
        targets.add_folders(folder);
    }
    for playlist in &mut playlists {
        for group in &mut playlist.groups {
            let action = playlist.rules.groups.get(&group.scanned.key);
            match playlist_destination(action, &catalog.vibes, &targets) {
                Ok(destination) => group.destination = destination,
                Err(issue) => playlist
                    .preview
                    .issues
                    .push(format!("{} · {issue}", group.label)),
            }
        }
    }
    let members: Vec<Vec<_>> = playlists
        .iter()
        .map(|playlist| {
            playlist
                .groups
                .iter()
                .map(|group| GroupMembers {
                    source: playlist.index,
                    labels: &group.scanned.labels,
                    suggested: &group.suggested,
                    paths: group.files.iter().map(|file| file.path.as_str()).collect(),
                    unavailable: group.unavailable.len(),
                })
                .collect()
        })
        .collect();
    let mut feeding = HashMap::<String, Vec<(usize, usize)>>::new();
    // Offer one-click creation only for names no other group would take.
    let mut names = HashMap::<String, usize>::new();
    for (source, playlist) in playlists.iter().enumerate() {
        for (place, group) in playlist.groups.iter().enumerate() {
            if let Some(destination) = &group.destination {
                targets.add_group(&members[source][place], destination);
                feeding
                    .entry(destination.path.slug())
                    .or_default()
                    .push((source, place));
            }
            if !group.scanned.exported
                && let Ok(path) = VibePath::parse(&group.suggested)
            {
                *names.entry(path.slug()).or_default() += 1;
            }
        }
    }
    targets.finish();
    let mut suggestions = suggest_vibes(&playlists, &members, &targets);
    let label = |&(source, place): &(usize, usize)| {
        let playlist: &PlannedPlaylists<'_> = &playlists[source];
        format!("{} · {}", playlist.app, playlist.groups[place].label)
    };
    let mut previews = Vec::new();
    for (source, playlist) in playlists.iter().enumerate() {
        let mut groups = Vec::new();
        for (place, group) in playlist.groups.iter().enumerate() {
            let paths = &members[source][place].paths;
            let skipped = paths.iter().filter(|path| targets.skipped(path)).count();
            let shared_with = group
                .destination
                .iter()
                .flat_map(|destination| &feeding[&destination.path.slug()])
                .filter(|&&other| other != (source, place))
                .map(label)
                .collect();
            let removed = playlist
                .prior
                .members
                .get(&group.scanned.key)
                .into_iter()
                .flatten()
                .filter(|path| !paths.contains(path.as_str()))
                .cloned()
                .collect();
            groups.push(PlaylistGroup {
                key: group.scanned.key.clone(),
                label: group.label.clone(),
                suggested_path: group.suggested.clone(),
                exported: group.scanned.exported,
                skipped,
                can_create: !group.scanned.exported
                    && !group.files.is_empty()
                    && skipped == 0
                    && group.unavailable.is_empty()
                    && VibePath::parse(&group.suggested).is_ok_and(|path| {
                        names.get(&path.slug()) == Some(&1) && !targets.contains(&path)
                    }),
                tracks: paths.len() + group.unavailable.len(),
                unavailable: group.unavailable.clone(),
                destination: group.destination.as_ref().map(|dest| dest.path.clone()),
                shared_with,
                suggestion: suggestions.remove(&(source, place)),
                removed,
            });
        }
        previews.push(groups);
    }
    drop(members);
    playlists
        .into_iter()
        .zip(previews)
        .map(|(mut playlist, groups)| {
            playlist.preview.groups = groups;
            finish_playlist(playlist, catalog, files)
        })
        .collect()
}

fn finish_playlist(
    playlist: PlannedPlaylists<'_>,
    catalog: &Catalog,
    files: &mut BTreeMap<String, BatchFile>,
) -> (usize, PlaylistPreview, SourceProfile) {
    let PlannedPlaylists {
        index,
        key,
        replaces,
        raw,
        prior,
        rules,
        groups,
        mut preview,
        ..
    } = playlist;
    for (key, paths) in &prior.members {
        if !paths.is_empty() && !groups.iter().any(|group| group.scanned.key == *key) {
            preview.notices.push(format!(
                "A previously imported group is missing · {key} ({} tracks)",
                paths.len()
            ));
        }
    }
    let mut destinations = BTreeMap::new();
    let mut members = BTreeMap::new();
    for group in groups {
        let key = &group.scanned.key;
        if matches!(rules.groups.get(key), None | Some(PlaylistAction::Ignore)) {
            continue;
        }
        for &found in &group.files {
            let file = files
                .entry(found.path.clone())
                .or_insert_with(|| BatchFile {
                    file: found.clone(),
                    stored: catalog.states.get(&found.path).cloned(),
                    assignments: BTreeMap::new(),
                });
            if let Some(destination) = &group.destination {
                file.add(destination, index, key);
            }
        }
        members.insert(
            key.clone(),
            group.files.iter().map(|file| file.path.clone()).collect(),
        );
        if let Some(destination) = group.destination {
            destinations.insert(key.clone(), destination);
        }
    }
    let profile = SourceProfile {
        key,
        replaces,
        raw,
        next: SavedProfile::Playlist(PlaylistProfile { rules, members }),
        destinations,
    };
    (index, preview, profile)
}

/// What the library already holds, read once for the whole batch.
struct Catalog {
    vibes: HashMap<VibeId, Vibe>,
    states: HashMap<String, StoredFileState>,
    memberships: HashMap<TrackId, BTreeSet<VibeId>>,
}

/// Vibes that more than one music folder source would feed, and still need the
/// DJ's approval. Folders that already feed a vibe from an earlier import were
/// approved then.
fn shared_folder_destinations(folders: &[(usize, CollectionPlan)]) -> Vec<VibePath> {
    struct Shared<'a> {
        path: &'a VibePath,
        source: usize,
        several: bool,
        settled: bool,
    }
    let mut targets = BTreeMap::<String, Shared<'_>>::new();
    for (index, plan) in folders {
        for folder in &plan.preview.folders {
            let Some(path) = &folder.destination else {
                continue;
            };
            if !matches!(
                folder.action,
                FolderAction::Vibe { .. } | FolderAction::Existing { .. }
            ) {
                continue;
            }
            let target = targets.entry(path.slug()).or_insert(Shared {
                path,
                source: *index,
                several: false,
                settled: true,
            });
            target.several |= target.source != *index;
            target.settled &= plan.settled.contains(&folder.relative);
        }
    }
    targets
        .into_values()
        .filter(|target| target.several && !target.settled)
        .map(|target| target.path.clone())
        .collect()
}

pub(super) fn plan_batch(
    library: &Library,
    mut sources: Vec<CollectionSource>,
    scan: &CollectionScan,
    combine_folders: Vec<VibePath>,
) -> Result<CollectionBatchPlan, CoreError> {
    let selected: HashSet<_> = sources.iter().map(source_key).collect();
    let continued = continued_exports(library, &sources)?;
    let waiting = library.pending_conversion_outputs()?;
    let mut folders = Vec::new();
    let mut playlists = Vec::new();
    for (index, source) in sources.iter_mut().enumerate() {
        match scan.get(source) {
            Snapshot::Folder(found) => {
                let CollectionSource::Folder { rules, .. } = source else {
                    unreachable!("source and snapshot must agree")
                };
                let plan = plan_from(library, found.clone(), rules.take())?;
                *rules = Some(plan.preview.rules.clone());
                folders.push((index, plan));
            }
            Snapshot::Playlist { groups, notices } => playlists.push(load_playlists(
                library,
                index,
                source,
                (groups, notices),
                &waiting,
                &selected,
                &continued,
            )?),
        }
    }

    let mut files = BTreeMap::<String, BatchFile>::new();
    let mut profiles = BTreeMap::new();
    for (index, folder) in &folders {
        profiles.insert(*index, folder_profile(folder));
        for entry in &folder.files {
            let file = files
                .entry(entry.source.path.clone())
                .or_insert_with(|| BatchFile {
                    file: entry.source.clone(),
                    stored: entry.stored.clone(),
                    assignments: BTreeMap::new(),
                });
            for dest in &entry.destinations {
                file.add(dest, *index, &entry.folder);
            }
        }
    }
    let folder_collisions = shared_folder_destinations(&folders);

    let mut memberships = HashMap::new();
    let mut playlist_previews = vec![None; sources.len()];
    if !playlists.is_empty() {
        let catalog = Catalog {
            vibes: library
                .vibes()?
                .into_iter()
                .map(|vibe| (vibe.id, vibe))
                .collect(),
            states: library
                .file_states_under("")?
                .into_iter()
                .map(|state| (state.path.clone(), state))
                .collect(),
            memberships: library.collection_memberships("")?,
        };
        for (index, preview, profile) in plan_playlists(playlists, &folders, &catalog, &mut files) {
            playlist_previews[index] = Some(preview);
            profiles.insert(index, profile);
        }
        memberships = catalog.memberships;
    } else if files.values().any(BatchFile::may_be_assigned) {
        memberships = library.collection_memberships("")?;
    }
    let suppressed: HashSet<_> = if files.values().any(BatchFile::may_be_assigned) {
        library.collection_suppressed_pairs()?.into_iter().collect()
    } else {
        HashSet::new()
    };
    let mut assignments = 0;
    for file in files.values_mut() {
        let track = file.stored.as_ref().map(|stored| stored.id);
        file.assignments.retain(|_, assignment| {
            let pair = track.zip(assignment.destination.id);
            if pair.is_some_and(|pair| suppressed.contains(&pair)) {
                return false;
            }
            assignment.add = pair.is_none_or(|(track, vibe)| {
                !memberships
                    .get(&track)
                    .is_some_and(|vibes| vibes.contains(&vibe))
            });
            assignments += usize::from(assignment.add);
            true
        });
    }
    Ok(CollectionBatchPlan {
        preview: CollectionBatchPreview {
            sources,
            folders: folders
                .into_iter()
                .map(|(_, folder)| folder.preview)
                .collect(),
            playlists: playlist_previews,
            folder_collisions,
            combine_folders,
            new_tracks: files.values().filter(|file| file.stored.is_none()).count(),
            index_only: files
                .values()
                .filter(|file| file.assignments.is_empty())
                .count(),
            assignments,
        },
        profiles: profiles.into_values().collect(),
        files,
    })
}

struct SavedDestinations {
    by_slug: HashMap<String, VibeId>,
    created: Vec<Vibe>,
    profiles_changed: bool,
}

fn save_profiles(
    library: &Library,
    profiles: &[SourceProfile],
) -> Result<SavedDestinations, CoreError> {
    let mut by_slug = HashMap::new();
    let mut created = Vec::new();
    let mut profiles_changed = false;
    for source in profiles {
        for dest in source.destinations.values() {
            let slug = dest.path.slug();
            let id = if let Some(id) = dest.id.or_else(|| by_slug.get(&slug).copied()) {
                id
            } else if let Some(vibe) = library.vibe_by_path(&dest.path)? {
                // An enclosing vibe may already have been created in this transaction.
                vibe.id
            } else {
                let vibe = library.create_vibe(&dest.path)?;
                let id = vibe.id;
                created.push(vibe);
                id
            };
            by_slug.insert(slug, id);
        }
        if let Some(old) = &source.replaces {
            library.move_collection_source(old, &source.key)?;
            profiles_changed = true;
        }
        let encoded = source.encode(|dest| by_slug.get(&dest.path.slug()).copied())?;
        if source.raw.as_deref() != Some(encoded.as_str()) {
            library.save_collection_profile(&source.key, &encoded)?;
            profiles_changed = true;
        }
    }
    Ok(SavedDestinations {
        by_slug,
        created,
        profiles_changed,
    })
}

fn profiles_and_provenance_unchanged(
    library: &Library,
    plan: &CollectionBatchPlan,
) -> Result<bool, CoreError> {
    let mut recorded = Vec::new();
    for source in &plan.profiles {
        if !source.unchanged()? {
            return Ok(false);
        }
        recorded.push(library.collection_contributions(&source.key)?);
    }
    for file in plan.files.values() {
        let Some(track) = file.stored.as_ref() else {
            return Ok(false);
        };
        for assignment in file.assignments.values() {
            let Some(vibe) = assignment.destination.id else {
                return Ok(false);
            };
            if assignment.sources.iter().any(|source| {
                !recorded[source.source]
                    .get(source.group.as_str())
                    .is_some_and(|pairs| pairs.contains(&(track.id, vibe)))
            }) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub fn apply_collection_batch(
    library: &Library,
    plan: &CollectionBatchPlan,
    backup_folder: &Path,
    on_commit: impl FnOnce(&Library, &[Vibe], &[(TrackId, VibeId)]) -> Result<(), CoreError>,
) -> Result<CollectionImportResult, CoreError> {
    let preview = &plan.preview;
    if preview
        .folder_collisions
        .iter()
        .any(|path| !preview.combine_folders.contains(path))
        || preview
            .folders
            .iter()
            .any(|folder| !folder.issues.is_empty() || !folder.collisions.is_empty())
        || preview
            .playlists
            .iter()
            .flatten()
            .any(|playlist| !playlist.issues.is_empty())
    {
        return Err(fail(
            "Resolve the source mappings in the preview before importing.",
        ));
    }
    if preview
        .folders
        .iter()
        .any(|folder| folder.blocked_paths > 0)
    {
        return Err(fail(
            "Some source paths couldn't be read. Review the files and refresh the preview.",
        ));
    }
    if preview
        .folders
        .iter()
        .any(|folder| backup_folder.starts_with(&folder.root))
    {
        return Err(fail(
            "Choose a collection outside the library backup folder’s parent tree.",
        ));
    }

    let mut sources = preview.sources.clone();
    if plan_collection_batch(library, sources.clone(), preview.combine_folders.clone())? != *plan {
        return Err(CoreError::CollectionChanged);
    }
    let reads = plan
        .files
        .values()
        .filter(|file| file.needs_read())
        .collect::<Vec<_>>();
    let recovered = plan
        .files
        .values()
        .filter_map(|file| {
            file.stored
                .as_ref()
                .filter(|stored| stored.missing_since.is_some())
                .map(|stored| stored.id)
        })
        .collect::<Vec<_>>();
    if reads.is_empty()
        && recovered.is_empty()
        && preview.assignments == 0
        && profiles_and_provenance_unchanged(library, plan)?
    {
        return Ok(CollectionImportResult {
            indexed: 0,
            assigned: 0,
            saved_rules: false,
            backup: None,
            warnings: Vec::new(),
        });
    }
    let (ready, findings): (Vec<_>, Vec<_>) = reads
        .par_iter()
        .map(|file| read_file(&file.file))
        .collect::<Vec<_>>()
        .into_iter()
        .unzip();
    let warnings: Vec<_> = findings.into_iter().flatten().collect();
    let unreadable = warnings
        .iter()
        .filter(|failure| !is_readable(Path::new(&failure.path)))
        .map(|failure| format!("{} · {}", failure.path, failure.reason))
        .collect::<Vec<_>>();
    if !unreadable.is_empty() {
        return Err(fail(format!(
            "Some files could not be opened. Refresh the preview or leave those groups out.\n{}",
            unreadable.join("\n")
        )));
    }

    let excluded = library.set_folders()?;
    let mut scan = CollectionScan::default();
    scan.read(&mut sources, &excluded)?;
    let fallback_backup = if library.backup_directory().is_none() {
        std::fs::create_dir_all(backup_folder)
            .map_err(|err| fail(format!("Couldn't prepare a library backup. {err}")))?;
        let backup = Builder::new()
            .prefix("collection-")
            .suffix(".sqlite")
            .tempfile_in(backup_folder)
            .map_err(|err| fail(format!("Couldn't prepare a library backup. {err}")))?;
        library.backup_to(backup.path())?;
        Some(backup)
    } else {
        None
    };
    library.transaction(|library| {
        if library.set_folders()? != excluded
            || plan_batch(library, sources, &scan, preview.combine_folders.clone())? != *plan
        {
            return Err(CoreError::CollectionChanged);
        }
        let managed_backup = library.backup_before_bulk_edit()?;
        let destinations = save_profiles(library, &plan.profiles)?;
        let saved =
            library.upsert_read_batch(&ready, true, overtone_audio::tags::READER_VERSION)?;
        library.set_missing(&recovered, None)?;
        let recorded: HashMap<_, _> = ready
            .iter()
            .zip(&saved)
            .map(|(track, (id, _))| (track.path.as_str(), *id))
            .collect();
        let mut assignments = Vec::new();
        let mut groups = BTreeMap::<VibeId, Vec<TrackId>>::new();
        let mut provenance_changed = false;
        for (path, file) in &plan.files {
            let id = recorded
                .get(path.as_str())
                .copied()
                .or_else(|| file.stored.as_ref().map(|file| file.id))
                .ok_or_else(|| fail("An approved track could not be indexed."))?;
            for (slug, assignment) in &file.assignments {
                let vibe = assignment
                    .destination
                    .id
                    .or_else(|| destinations.by_slug.get(slug).copied())
                    .ok_or_else(|| fail("An approved destination could not be created."))?;
                if assignment.add {
                    groups.entry(vibe).or_default().push(id);
                    assignments.push((id, vibe));
                }
                for (index, source) in assignment.sources.iter().enumerate() {
                    provenance_changed |= library.record_collection_assignment(
                        &plan.profiles[source.source].key,
                        &source.group,
                        id,
                        vibe,
                        assignment.add && index == 0,
                    )?;
                }
            }
        }
        for (vibe, tracks) in groups {
            library.assign_vibe_in_import(&tracks, vibe)?;
        }
        let indexed = saved
            .iter()
            .filter(|(_, outcome)| *outcome != UpsertOutcome::Unchanged)
            .count();
        let changed = indexed > 0
            || !assignments.is_empty()
            || !recovered.is_empty()
            || destinations.profiles_changed
            || provenance_changed;
        let backup = if changed {
            on_commit(library, &destinations.created, &assignments)?;
            let path = match (managed_backup, fallback_backup) {
                (Some(saved), _) => saved.path,
                (None, Some(backup)) => {
                    backup
                        .keep()
                        .map_err(|err| fail(format!("Couldn't keep the library backup. {err}")))?
                        .1
                }
                (None, None) => return Err(fail("No library backup was saved.")),
            };
            Some(path.to_string_lossy().into_owned())
        } else {
            if let Some(backup) = managed_backup {
                library.discard_unchanged_bulk_backup(&backup);
            }
            None
        };
        Ok(CollectionImportResult {
            indexed,
            assigned: assignments.len(),
            saved_rules: destinations.profiles_changed,
            backup,
            warnings,
        })
    })
}
