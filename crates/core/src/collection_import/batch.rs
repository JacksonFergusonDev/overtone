//! Combine source-specific decisions into a single approved catalog change.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use overtone_library::{Library, StoredFileState, UpsertOutcome};
use overtone_model::{TrackId, Vibe, VibeId, VibePath};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use tempfile::Builder;

use crate::CoreError;
use crate::scan::{
    CollectionFiles, FoundFile, ScanFailure, is_readable, read_file, walk_collection,
};

use super::dj_sources::{self, Groups, Reference};
use super::playlist_matching::FolderEvidence;
use super::{
    CollectionBatchPreview, CollectionImportResult, CollectionPlan, CollectionSource, Destination,
    FolderAction, PlaylistAction, PlaylistGroup, PlaylistPreview, PlaylistRules, Profile, by_id,
    fail, needs_read, plan_from,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
struct PlaylistProfile {
    rules: PlaylistRules,
    destinations: BTreeMap<String, VibeId>,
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
    raw: Option<String>,
    next: SavedProfile,
    destinations: BTreeMap<String, Destination>,
}

impl SourceProfile {
    fn encode(
        &self,
        mut resolve: impl FnMut(&Destination) -> Option<VibeId>,
    ) -> Result<String, CoreError> {
        let mut profile = self.next.clone();
        let ids = match &mut profile {
            SavedProfile::Folder(profile) => &mut profile.destinations,
            SavedProfile::Playlist(profile) => &mut profile.destinations,
        };
        for (key, destination) in &self.destinations {
            if let Some(id) = resolve(destination) {
                ids.insert(key.clone(), id);
            }
        }
        match &profile {
            SavedProfile::Folder(profile) => serde_json::to_string(profile),
            SavedProfile::Playlist(profile) => serde_json::to_string(profile),
        }
        .map_err(|err| fail(format!("Couldn't save the collection rules. {err}")))
    }

    fn unchanged(&self) -> Result<bool, CoreError> {
        if self.destinations.values().any(|dest| dest.id.is_none()) {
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

enum Snapshot {
    Folder(CollectionFiles),
    Playlist {
        key: String,
        groups: Groups,
        notices: Vec<String>,
    },
}

fn snapshot(source: &mut CollectionSource, excluded: &[String]) -> Result<Snapshot, CoreError> {
    let (kind, path) = match source {
        CollectionSource::Folder { path, .. } => {
            let snapshot = walk_collection(Path::new(path), excluded)?;
            path.clone_from(&snapshot.root);
            return Ok(Snapshot::Folder(snapshot));
        }
        CollectionSource::Serato { path, .. } => ("serato", path),
        CollectionSource::Rekordbox { path, .. } => ("rekordbox", path),
    };
    let canonical = std::fs::canonicalize(&*path).map_err(|err| fail(format!("{path} · {err}")))?;
    if kind == "serato" && !canonical.ends_with("Subcrates") {
        return Err(fail("Choose Serato’s Subcrates folder."));
    }
    canonical
        .to_str()
        .ok_or_else(|| fail("The source path is not valid UTF-8."))?
        .clone_into(path);
    let key = format!("{kind}:{path}");
    let (groups, notices) = dj_sources::read(source)?;
    Ok(Snapshot::Playlist {
        key,
        groups,
        notices,
    })
}

struct Discovery {
    snapshots: Vec<Snapshot>,
    references: HashMap<Reference, Result<FoundFile, ScanFailure>>,
}

fn discover(sources: &mut [CollectionSource], excluded: &[String]) -> Result<Discovery, CoreError> {
    if sources.is_empty() {
        return Err(fail("Add at least one collection source."));
    }
    let mut keys = HashSet::new();
    let mut references = HashMap::new();
    let snapshots = sources
        .iter_mut()
        .map(|source| {
            let found = snapshot(source, excluded)?;
            let key = match &found {
                Snapshot::Folder(files) => &files.root,
                Snapshot::Playlist { key, groups, .. } => {
                    for reference in groups.values().flat_map(|group| &group.references) {
                        references
                            .entry(reference.clone())
                            .or_insert_with(|| dj_sources::resolve(reference, excluded));
                    }
                    key
                }
            };
            if !keys.insert(key.clone()) {
                return Err(fail(format!("The same source was selected twice · {key}")));
            }
            Ok(found)
        })
        .collect::<Result<_, _>>()?;
    Ok(Discovery {
        snapshots,
        references,
    })
}

pub fn plan_collection_batch(
    library: &Library,
    mut sources: Vec<CollectionSource>,
    combine_folders: Vec<VibePath>,
) -> Result<CollectionBatchPlan, CoreError> {
    let excluded = library.set_folders()?;
    let snapshots = discover(&mut sources, &excluded)?;
    plan_batch(library, sources, snapshots, combine_folders)
}

pub(super) fn single_folder_batch(
    library: &Library,
    original: &CollectionPlan,
) -> Result<CollectionBatchPlan, CoreError> {
    let mut sources = vec![CollectionSource::Folder {
        path: original.preview.root.clone(),
        rules: Some(original.preview.rules.clone()),
    }];
    let excluded = library.set_folders()?;
    let snapshots = discover(&mut sources, &excluded)?;
    let [Snapshot::Folder(files)] = snapshots.snapshots.as_slice() else {
        unreachable!("single folder source")
    };
    if plan_from(library, files.clone(), Some(original.preview.rules.clone()))? != *original {
        return Err(CoreError::CollectionChanged);
    }
    plan_batch(library, sources, snapshots, Vec::new())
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

fn playlist_destination(
    action: Option<&PlaylistAction>,
    saved: Option<VibeId>,
    vibes: &HashMap<VibeId, Vibe>,
    folders: &FolderEvidence<'_>,
    reserved: &mut HashSet<String>,
) -> Result<Option<Destination>, String> {
    if let Some(id) = saved {
        return by_id(vibes, id).map(Some);
    }
    match action {
        None | Some(PlaylistAction::Ignore | PlaylistAction::IndexOnly) => Ok(None),
        Some(PlaylistAction::Existing { vibe_id }) => by_id(vibes, *vibe_id).map(Some),
        Some(PlaylistAction::Folder { root, relative }) => folders
            .destination(root, relative)
            .map(Some)
            .ok_or_else(|| "Choose a folder that maps to a vibe.".to_owned()),
        Some(PlaylistAction::New { path }) => {
            let path = VibePath::parse(path).map_err(|err| err.to_string())?;
            if !reserved.insert(path.slug()) {
                return Err(format!(
                    "{path} is already a vibe or a proposed destination. Choose it directly or enter another name."
                ));
            }
            Ok(Some(Destination { path, id: None }))
        }
    }
}

struct PlaylistPlanner<'a, 'folders> {
    folders: &'a FolderEvidence<'folders>,
    vibes: &'a HashMap<VibeId, Vibe>,
    waiting: &'a HashSet<String>,
    reserved: HashSet<String>,
    states: HashMap<String, StoredFileState>,
    references: HashMap<Reference, Result<FoundFile, ScanFailure>>,
}

impl PlaylistPlanner<'_, '_> {
    fn plan(
        &mut self,
        index: usize,
        groups: Groups,
        prior: &PlaylistProfile,
        rules: PlaylistRules,
        files: &mut BTreeMap<String, BatchFile>,
        preview: &mut PlaylistPreview,
    ) -> (PlaylistProfile, BTreeMap<String, Destination>) {
        let mut next = PlaylistProfile {
            rules,
            ..PlaylistProfile::default()
        };
        let mut destinations = BTreeMap::new();
        for (key, group) in groups {
            let label = group.labels.join(" / ");
            let action = next.rules.groups.get(&key);
            let saved = prior
                .destinations
                .get(&key)
                .copied()
                .filter(|_| prior.rules.groups.get(&key) == action);
            let destination = match playlist_destination(
                action,
                saved,
                self.vibes,
                self.folders,
                &mut self.reserved,
            ) {
                Ok(dest) => dest,
                Err(issue) => {
                    preview.issues.push(format!("{label} · {issue}"));
                    None
                }
            };
            let mut paths = BTreeSet::new();
            let mut unavailable = Vec::new();
            for reference in group.references {
                match &self.references[&reference] {
                    Ok(found) if !self.waiting.contains(&found.path) => {
                        if paths.insert(found.path.clone())
                            && action.is_some_and(|action| *action != PlaylistAction::Ignore)
                        {
                            let file =
                                files
                                    .entry(found.path.clone())
                                    .or_insert_with(|| BatchFile {
                                        file: found.clone(),
                                        stored: self.states.get(&found.path).cloned(),
                                        assignments: BTreeMap::new(),
                                    });
                            if let Some(dest) = &destination {
                                file.add(dest, index, &key);
                            }
                        }
                    }
                    Ok(found) => unavailable.push(ScanFailure::new(
                        Path::new(&found.path),
                        "conversion output is awaiting relocation",
                    )),
                    Err(failure) => unavailable.push(failure.clone()),
                }
            }
            let removed = prior
                .members
                .get(&key)
                .into_iter()
                .flatten()
                .filter(|path| !paths.contains(*path))
                .cloned()
                .collect();
            let suggestion = action
                .is_none()
                .then(|| {
                    self.folders
                        .suggest(&group.labels, &paths, unavailable.len())
                })
                .flatten();
            let skipped = paths
                .iter()
                .filter(|path| self.folders.skipped(path))
                .count();
            let suggested_path = group
                .labels
                .iter()
                .map(|label| VibePath::normalize_import_label(label))
                .collect::<Vec<_>>()
                .join("/");
            preview.groups.push(PlaylistGroup {
                key: key.clone(),
                label,
                suggested_path,
                skipped,
                can_create: false,
                tracks: paths.len() + unavailable.len(),
                unavailable,
                destination: destination.as_ref().map(|dest| dest.path.clone()),
                suggestion,
                removed,
            });
            if let Some(dest) = destination {
                destinations.insert(key.clone(), dest);
            }
            if action.is_some_and(|action| *action != PlaylistAction::Ignore) {
                next.members.insert(key, paths);
            }
        }
        for (key, paths) in &prior.members {
            if !next.members.contains_key(key)
                && !preview.groups.iter().any(|group| group.key == *key)
                && !paths.is_empty()
            {
                preview.notices.push(format!(
                    "A previously imported group is missing · {key} ({} tracks)",
                    paths.len()
                ));
            }
        }
        for (key, &id) in &prior.destinations {
            if !destinations.contains_key(key)
                && next
                    .rules
                    .groups
                    .get(key)
                    .is_some_and(|action| prior.rules.groups.get(key) == Some(action))
            {
                next.destinations.insert(key.clone(), id);
            }
        }
        (next, destinations)
    }
}

fn plan_batch(
    library: &Library,
    mut sources: Vec<CollectionSource>,
    discovery: Discovery,
    combine_folders: Vec<VibePath>,
) -> Result<CollectionBatchPlan, CoreError> {
    let mut folders = Vec::new();
    let mut playlists = Vec::new();
    for (index, (source, found)) in sources.iter_mut().zip(discovery.snapshots).enumerate() {
        match (source, found) {
            (CollectionSource::Folder { rules, .. }, Snapshot::Folder(found)) => {
                let plan = plan_from(library, found, rules.take())?;
                *rules = Some(plan.preview.rules.clone());
                folders.push((index, plan));
            }
            (
                _,
                Snapshot::Playlist {
                    key,
                    groups,
                    notices,
                },
            ) => playlists.push((index, key, groups, notices)),
            _ => unreachable!("source and snapshot must agree"),
        }
    }

    let mut evidence = FolderEvidence::default();
    let mut files = BTreeMap::<String, BatchFile>::new();
    let mut profiles = BTreeMap::new();
    let mut targets = BTreeMap::<String, (VibePath, usize)>::new();
    let mut folder_collisions = Vec::new();
    for (index, folder) in &folders {
        evidence.add(folder);
        let profile = folder_profile(folder);
        for dest in profile.destinations.values() {
            let (path, first_source) = targets
                .entry(dest.path.slug())
                .or_insert_with(|| (dest.path.clone(), *index));
            if *first_source != *index && !folder_collisions.contains(path) {
                folder_collisions.push(path.clone());
            }
        }
        profiles.insert(*index, profile);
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
    let mut playlist_previews = vec![None; sources.len()];
    if !playlists.is_empty() {
        let vibes: HashMap<_, _> = library
            .vibes()?
            .into_iter()
            .map(|vibe| (vibe.id, vibe))
            .collect();
        let states = library
            .file_states_under("")?
            .into_iter()
            .map(|state| (state.path.clone(), state))
            .collect();
        let waiting = library.pending_conversion_outputs()?;
        let reserved = vibes
            .values()
            .map(|vibe| vibe.path.slug())
            .chain(targets.into_keys())
            .collect();
        let mut planner = PlaylistPlanner {
            folders: &evidence,
            vibes: &vibes,
            waiting: &waiting,
            reserved,
            states,
            references: discovery.references,
        };
        for (index, key, groups, notices) in playlists {
            let raw = library.collection_profile(&key)?;
            let prior: PlaylistProfile = raw
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|err| fail(format!("Couldn't read the saved playlist rules. {err}")))?
                .unwrap_or_default();
            let (CollectionSource::Serato {
                rules: source_rules,
                ..
            }
            | CollectionSource::Rekordbox {
                rules: source_rules,
                ..
            }) = &mut sources[index]
            else {
                unreachable!("expected a DJ source");
            };
            let rules = source_rules
                .get_or_insert_with(|| prior.rules.clone())
                .clone();
            let mut preview = PlaylistPreview {
                groups: Vec::new(),
                issues: Vec::new(),
                notices,
            };
            let (next, destinations) =
                planner.plan(index, groups, &prior, rules, &mut files, &mut preview);
            profiles.insert(
                index,
                SourceProfile {
                    key,
                    raw,
                    next: SavedProfile::Playlist(next),
                    destinations,
                },
            );
            playlist_previews[index] = Some(preview);
        }
        // Only offer one-click creation for unique, valid destinations across
        // the whole preview, including explicit choices in later sources.
        let mut counts = HashMap::new();
        for group in playlist_previews.iter().flatten().flat_map(|p| &p.groups) {
            if let Ok(path) = VibePath::parse(&group.suggested_path) {
                *counts.entry(path.slug()).or_insert(0_usize) += 1;
            }
        }
        for group in playlist_previews
            .iter_mut()
            .flatten()
            .flat_map(|p| &mut p.groups)
        {
            group.can_create = group.tracks > 0
                && group.skipped == 0
                && group.unavailable.is_empty()
                && VibePath::parse(&group.suggested_path).is_ok_and(|path| {
                    let slug = path.slug();
                    counts.get(&slug) == Some(&1) && !planner.reserved.contains(&slug)
                });
        }
    }

    let (memberships, suppressed) = if files
        .values()
        .any(|file| file.stored.is_some() && !file.assignments.is_empty())
    {
        (
            library.collection_memberships("")?,
            library
                .collection_suppressed_pairs()?
                .into_iter()
                .collect::<HashSet<_>>(),
        )
    } else {
        (HashMap::new(), HashSet::new())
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
    let snapshots = discover(&mut sources, &excluded)?;
    std::fs::create_dir_all(backup_folder)
        .map_err(|err| fail(format!("Couldn't prepare a library backup. {err}")))?;
    let backup = Builder::new()
        .prefix("collection-")
        .suffix(".sqlite")
        .tempfile_in(backup_folder)
        .map_err(|err| fail(format!("Couldn't prepare a library backup. {err}")))?;
    library.backup_to(backup.path())?;
    library.transaction(|library| {
        if library.set_folders()? != excluded
            || plan_batch(library, sources, snapshots, preview.combine_folders.clone())? != *plan
        {
            return Err(CoreError::CollectionChanged);
        }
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
            library.assign_vibe(&tracks, vibe)?;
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
            let (_, path) = backup
                .keep()
                .map_err(|err| fail(format!("Couldn't keep the library backup. {err}")))?;
            Some(path.to_string_lossy().into_owned())
        } else {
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
