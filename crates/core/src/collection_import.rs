//! Read-only planning and transactional application of folder collections.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use overtone_library::{Library, StoredFileState, UpsertOutcome};
use overtone_model::{TrackId, Vibe, VibeId, VibePath};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use tempfile::Builder;

use crate::CoreError;
use crate::scan::{CollectionFiles, FoundFile, is_readable, read_file, walk_collection};

mod matching;
mod types;

use matching::{LabelCandidate, comparison_label, parent_key, suggest};
pub use types::*;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
struct Profile {
    rules: CollectionRules,
    /// Folder targets follow a vibe after its path changes.
    destinations: BTreeMap<String, VibeId>,
    paths: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SourceFolder {
    label: String,
    parent: Option<String>,
    total: usize,
    files: Vec<FoundFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Destination {
    path: VibePath,
    id: Option<VibeId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PlannedFile {
    source: FoundFile,
    folder: String,
    stored: Option<StoredFileState>,
    destinations: Vec<Destination>,
    /// Direct assignments and suppressed pairs affect the diff the DJ saw.
    assigned: BTreeSet<VibeId>,
    removed: BTreeSet<VibeId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionPlan {
    pub preview: CollectionPreview,
    raw_profile: Option<String>,
    files: Vec<PlannedFile>,
}

impl PlannedFile {
    fn needs_read(&self) -> bool {
        self.stored.as_ref().is_none_or(|stored| {
            stored.file_size != self.source.file_size
                || stored.modified_at != self.source.modified_at
                || stored.reader_version != overtone_audio::tags::READER_VERSION
        })
    }

    fn needs_assignment(&self, dest: &Destination) -> bool {
        dest.id
            .is_none_or(|id| !self.assigned.contains(&id) && !self.removed.contains(&id))
    }
}

fn fail(reason: impl Into<String>) -> CoreError {
    CoreError::Collection(reason.into())
}

fn decode_profile(raw: Option<&str>) -> Result<Profile, CoreError> {
    match raw {
        Some(raw) => serde_json::from_str(raw)
            .map_err(|err| fail(format!("Couldn't read the saved collection rules. {err}"))),
        None => Ok(Profile::default()),
    }
}

pub fn plan_collection(
    library: &Library,
    source: &Path,
    rules: Option<CollectionRules>,
) -> Result<CollectionPlan, CoreError> {
    let discovery = walk_collection(source, &library.set_folders()?)?;
    plan_from(library, discovery, rules)
}

fn folder_id(source: &Path, directory: &Path) -> Option<String> {
    let relative = directory.strip_prefix(source).ok()?;
    let parts = relative
        .iter()
        .map(|part| part.to_str())
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

fn source_folders(discovery: &CollectionFiles) -> BTreeMap<String, SourceFolder> {
    let root = Path::new(&discovery.root);
    let mut result = BTreeMap::new();
    for directory in &discovery.folders {
        let Some(relative) = folder_id(root, directory) else {
            continue;
        };
        result.insert(
            relative,
            SourceFolder {
                label: directory
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Collection")
                    .to_owned(),
                parent: directory
                    .parent()
                    .and_then(|parent| folder_id(root, parent)),
                total: 0,
                files: Vec::new(),
            },
        );
    }
    for file in &discovery.files {
        if let Some(relative) = Path::new(&file.path)
            .parent()
            .and_then(|parent| folder_id(root, parent))
            && let Some(folder) = result.get_mut(&relative)
        {
            folder.files.push(file.clone());
            folder.total += 1;
        }
    }
    let levels: Vec<String> = result.keys().rev().cloned().collect();
    for relative in levels {
        let folder = &result[&relative];
        if let Some(parent) = folder.parent.clone() {
            let total = folder.total;
            if let Some(parent) = result.get_mut(&parent) {
                parent.total += total;
            }
        }
    }
    result
}

/// Finds equal sets of sibling labels under parents at the same depth.
fn repeated_patterns(folders: &BTreeMap<String, SourceFolder>) -> Vec<CollectionPattern> {
    let mut children = BTreeMap::<&str, BTreeMap<String, &str>>::new();
    for (relative, folder) in folders {
        if let Some(parent) = &folder.parent {
            children
                .entry(parent)
                .or_default()
                .insert(comparison_label(&folder.label), relative);
        }
    }
    let mut groups = BTreeMap::<_, Vec<Vec<String>>>::new();
    for (parent, siblings) in &children {
        if parent.is_empty() || siblings.len() < 2 {
            continue;
        }
        let labels: Vec<String> = siblings.keys().cloned().collect();
        let paths = siblings.values().map(|&path| path.to_owned()).collect();
        groups
            .entry((parent.split('/').count(), labels))
            .or_default()
            .push(paths);
    }
    groups
        .into_iter()
        .filter(|(_, matches)| matches.len() >= 2)
        .map(|((depth, labels), matches)| {
            let partial = children
                .iter()
                .filter(|(parent, siblings)| {
                    !parent.is_empty()
                        && parent.split('/').count() == depth
                        && siblings.keys().any(|label| labels.contains(label))
                        && (siblings.len() != labels.len()
                            || siblings.keys().any(|label| !labels.contains(label)))
                })
                .map(|(&parent, _)| parent.to_owned())
                .collect();
            CollectionPattern {
                labels,
                matches,
                partial,
            }
        })
        .collect()
}

fn source_parent(relative: &str) -> &str {
    relative.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn numbered_disc(label: &str) -> bool {
    let key = comparison_label(label);
    ["cd", "disc", "disk"].iter().any(|prefix| {
        key.strip_prefix(prefix)
            .map(str::trim)
            .is_some_and(|suffix| {
                !suffix.is_empty() && suffix.chars().all(|character| character.is_ascii_digit())
            })
    })
}

fn indexed_album(folder: &SourceFolder, tags: &HashMap<String, (String, String)>) -> bool {
    if folder.files.len() < 3 {
        return false;
    }
    let label = comparison_label(&folder.label);
    let mut counts = HashMap::<(String, String), usize>::new();
    for file in &folder.files {
        let Some((album, artist)) = tags.get(&file.path) else {
            continue;
        };
        let album = comparison_label(album);
        if album.chars().count() < 4
            || !label.match_indices(&album).any(|(start, matched)| {
                let before = label[..start].chars().next_back();
                let after = label[start + matched.len()..].chars().next();
                before.is_none_or(|ch| !ch.is_alphanumeric())
                    && after.is_none_or(|ch| !ch.is_alphanumeric())
            })
        {
            continue;
        }
        *counts.entry((album, comparison_label(artist))).or_default() += 1;
    }
    counts.into_values().any(|count| {
        count >= 3 && count >= folder.files.len().saturating_sub(folder.files.len() / 5)
    })
}

fn suggest_labels(
    folders: &mut [CollectionFolder],
    rules: &CollectionRules,
    profile: &Profile,
    mappings: &BTreeMap<String, ParentContext>,
    vibes: &HashMap<VibeId, Vibe>,
) {
    let mut source = HashMap::<String, Vec<LabelCandidate>>::new();
    let mut existing = HashMap::<String, Vec<LabelCandidate>>::new();
    let mut discs = HashMap::<String, usize>::new();
    for folder in folders
        .iter()
        .filter(|folder| !folder.relative.is_empty() && folder.total > 0)
    {
        let parent = source_parent(&folder.relative).to_owned();
        if numbered_disc(&folder.label) {
            *discs.entry(parent.clone()).or_default() += 1;
        }
        source.entry(parent).or_default().push(LabelCandidate::new(
            &folder.label,
            None,
            folder.total,
        ));
    }
    for vibe in vibes.values() {
        existing
            .entry(parent_key(&vibe.path))
            .or_default()
            .push(LabelCandidate::for_vibe(vibe));
    }
    for folder in folders {
        if rules.folders.contains_key(&folder.relative)
            || profile.destinations.contains_key(&folder.relative)
        {
            continue;
        }
        if folder.index_only_hint.is_none()
            && discs.get(&folder.relative).is_some_and(|&count| count >= 2)
        {
            folder.index_only_hint = Some(CollectionFolderHint::NumberedDiscs);
        }
        if folder.relative.is_empty() || folder.total == 0 || folder.action == FolderAction::Skip {
            continue;
        }
        let parent = source_parent(&folder.relative);
        let destination_parent = mappings
            .get(parent)
            .and_then(|context| {
                context
                    .destination
                    .as_ref()
                    .map(|vibe| vibe.path.slug())
                    .or_else(|| (context.branch == Branch::Vibes).then(String::new))
            })
            .or_else(|| VibePath::parse(parent).ok().map(|path| path.slug()))
            .unwrap_or_default();
        let mut candidates: Vec<_> = source.get(parent).into_iter().flatten().collect();
        candidates.extend(existing.get(&destination_parent).into_iter().flatten());
        let genre_context = parent.is_empty()
            || comparison_label(parent.rsplit('/').next().unwrap_or_default()) == "genres";
        folder.label_matches = suggest(&folder.label, &candidates, folder.total, genre_context);
    }
}

fn under(folder: &str, ancestor: &str) -> bool {
    ancestor.is_empty()
        || folder == ancestor
        || folder
            .strip_prefix(ancestor)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn same_rule_prefix(relative: &str, new: &CollectionRules, prior: &CollectionRules) -> bool {
    new.mirror == prior.mirror
        && new
            .folders
            .iter()
            .chain(&prior.folders)
            .filter(|(folder, _)| under(relative, folder))
            .all(|(folder, _)| new.folders.get(folder) == prior.folders.get(folder))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Branch {
    Vibes,
    Index,
    Skip,
}

#[derive(Clone)]
struct ParentContext {
    branch: Branch,
    destination: Option<Destination>,
    also: Option<VibeId>,
}

#[derive(Clone)]
struct FolderMapping {
    context: ParentContext,
    direct: Option<Destination>,
    action: FolderAction,
}

fn by_id(vibes: &HashMap<VibeId, Vibe>, id: VibeId) -> Result<Destination, String> {
    vibes
        .get(&id)
        .map(|vibe| Destination {
            path: vibe.path.clone(),
            id: Some(id),
        })
        .ok_or_else(|| "The destination vibe was deleted. Choose a new destination.".to_owned())
}

fn folder_mapping(
    folder: &SourceFolder,
    parent: &ParentContext,
    rule: Option<&FolderRule>,
    saved: Option<VibeId>,
    vibes: &HashMap<VibeId, Vibe>,
    existing: &HashMap<String, VibeId>,
) -> Result<FolderMapping, String> {
    let action = rule.map_or_else(
        || match parent.branch {
            Branch::Vibes if folder.parent.is_some() => FolderAction::Vibe { name: None },
            Branch::Vibes => FolderAction::Flatten {
                assign_direct: false,
            },
            Branch::Index => FolderAction::IndexOnly,
            Branch::Skip => FolderAction::Skip,
        },
        |rule| rule.action.clone(),
    );
    let mut context = parent.clone();
    if let Some(also) = rule.and_then(|rule| rule.also) {
        by_id(vibes, also)?;
        context.also = Some(also);
    }
    let direct = match &action {
        FolderAction::Vibe { name } => {
            let destination = if let Some(id) = saved {
                by_id(vibes, id)?
            } else {
                let label = name.as_deref().unwrap_or(&folder.label);
                if label.contains('/') {
                    return Err("Use a single vibe name for this folder.".to_owned());
                }
                let path = context
                    .destination
                    .as_ref()
                    .map_or_else(
                        || VibePath::parse(label),
                        |destination| destination.path.join(label),
                    )
                    .map_err(|err| err.to_string())?;
                if let Some(&id) = existing.get(&path.slug()) {
                    by_id(vibes, id)?
                } else {
                    Destination { path, id: None }
                }
            };
            context.branch = Branch::Vibes;
            context.destination = Some(destination.clone());
            Some(destination)
        }
        FolderAction::Existing { vibe_id } => {
            let destination = by_id(vibes, *vibe_id)?;
            context.branch = Branch::Vibes;
            context.destination = Some(destination.clone());
            Some(destination)
        }
        FolderAction::Flatten { assign_direct } => {
            context.branch = Branch::Vibes;
            if *assign_direct {
                context.destination.clone()
            } else {
                None
            }
        }
        FolderAction::IndexOnly => {
            context.branch = Branch::Index;
            context.also = None;
            None
        }
        FolderAction::Skip => {
            context.branch = Branch::Skip;
            context.also = None;
            None
        }
    };
    Ok(FolderMapping {
        context,
        direct,
        action,
    })
}

fn plan_from(
    library: &Library,
    mut discovery: CollectionFiles,
    rules: Option<CollectionRules>,
) -> Result<CollectionPlan, CoreError> {
    let source = discovery.root.clone();
    let raw_profile = library.collection_profile(&source)?;
    let profile = decode_profile(raw_profile.as_deref())?;
    let rules = rules.unwrap_or_else(|| profile.rules.clone());
    let waiting = library.pending_conversion_outputs()?;
    discovery.files.retain(|file| !waiting.contains(&file.path));
    let folders = source_folders(&discovery);
    let stored: HashMap<_, _> = library
        .file_states_under(&source)?
        .into_iter()
        .map(|state| (state.path.clone(), state))
        .collect();
    let memberships = library.collection_memberships(&source)?;
    let album_tags = library.collection_album_tags(&source)?;
    let removed: HashSet<_> = library
        .collection_removed_pairs(&source)?
        .into_iter()
        .collect();
    let vibes: HashMap<_, _> = library
        .vibes()?
        .into_iter()
        .map(|vibe| (vibe.id, vibe))
        .collect();
    let existing: HashMap<_, _> = vibes
        .values()
        .map(|vibe| (vibe.path.slug(), vibe.id))
        .collect();
    let root = ParentContext {
        branch: if rules.mirror {
            Branch::Vibes
        } else {
            Branch::Index
        },
        destination: None,
        also: None,
    };
    let mut mappings = BTreeMap::<String, ParentContext>::new();
    let mut preview = CollectionPreview {
        root: source,
        folders: Vec::new(),
        patterns: repeated_patterns(&folders),
        rules,
        previously_imported: raw_profile.is_some(),
        new_tracks: 0,
        assignments: 0,
        index_only: 0,
        skipped: 0,
        previously_present: Vec::new(),
        collisions: Vec::new(),
        issues: Vec::new(),
        unreadable: discovery.failures,
        blocked_paths: 0,
    };
    let mut files = Vec::<PlannedFile>::new();
    let mut targets = BTreeMap::<String, (VibePath, usize)>::new();
    for (relative, folder) in folders {
        let parent = folder
            .parent
            .as_ref()
            .and_then(|id| mappings.get(id))
            .unwrap_or(&root);
        let prior = profile
            .destinations
            .get(&relative)
            .copied()
            .filter(|_| same_rule_prefix(&relative, &preview.rules, &profile.rules));
        let mapping = match folder_mapping(
            &folder,
            parent,
            preview.rules.folders.get(&relative),
            prior,
            &vibes,
            &existing,
        ) {
            Ok(mapping) => mapping,
            Err(err) => {
                preview.issues.push(format!("{} · {err}", folder.label));
                FolderMapping {
                    context: ParentContext {
                        branch: Branch::Index,
                        destination: None,
                        also: None,
                    },
                    direct: None,
                    action: preview
                        .rules
                        .folders
                        .get(&relative)
                        .map_or(FolderAction::Vibe { name: None }, |rule| {
                            rule.action.clone()
                        }),
                }
            }
        };
        let count = folder.files.len();
        let index_only_hint = (prior.is_none()
            && !preview.rules.folders.contains_key(&relative)
            && indexed_album(&folder, &album_tags))
        .then_some(CollectionFolderHint::SameAlbum);
        if mapping.context.branch == Branch::Skip {
            preview.skipped += count;
        } else {
            let also = mapping
                .context
                .also
                .map(|id| by_id(&vibes, id))
                .transpose()
                .map_err(fail)?;
            let mut destinations: Vec<_> = mapping.direct.iter().cloned().collect();
            if let Some(also) = also
                && !destinations
                    .iter()
                    .any(|d| d.path.slug() == also.path.slug())
            {
                destinations.push(also);
            }
            if destinations.is_empty() {
                preview.index_only += count;
            }
            for source in folder.files {
                let stored = stored.get(&source.path).cloned();
                preview.new_tracks += usize::from(stored.is_none());
                let id = stored.as_ref().map(|file| file.id);
                let assigned = id
                    .and_then(|id| memberships.get(&id).cloned())
                    .unwrap_or_default();
                let deleted = destinations
                    .iter()
                    .filter_map(|dest| dest.id)
                    .filter(|vibe| id.is_some_and(|id| removed.contains(&(id, *vibe))))
                    .collect();
                let file = PlannedFile {
                    source,
                    folder: relative.clone(),
                    stored,
                    destinations: destinations.clone(),
                    assigned,
                    removed: deleted,
                };
                preview.assignments += file
                    .destinations
                    .iter()
                    .filter(|dest| file.needs_assignment(dest))
                    .count();
                files.push(file);
            }
        }
        if let Some(dest) = &mapping.direct
            && matches!(
                mapping.action,
                FolderAction::Vibe { .. } | FolderAction::Existing { .. }
            )
        {
            let target = targets
                .entry(dest.path.slug())
                .or_insert_with(|| (dest.path.clone(), 0));
            target.1 += 1;
        }
        preview.folders.push(CollectionFolder {
            relative: relative.clone(),
            label: folder.label,
            direct: count,
            total: folder.total,
            action: mapping.action,
            destination: mapping.direct.as_ref().map(|dest| dest.path.clone()),
            existing: mapping.direct.as_ref().and_then(|dest| dest.id),
            also: mapping.context.also,
            label_matches: Vec::new(),
            index_only_hint,
        });
        mappings.insert(relative, mapping.context);
    }
    suggest_labels(
        &mut preview.folders,
        &preview.rules,
        &profile,
        &mappings,
        &vibes,
    );
    preview.blocked_paths = preview
        .unreadable
        .iter()
        .filter(|failure| {
            let Some(relative) = folder_id(Path::new(&preview.root), Path::new(&failure.path))
            else {
                return true;
            };
            mappings
                .iter()
                .rev()
                .find(|(parent, _)| under(&relative, parent))
                .is_none_or(|(_, context)| context.branch != Branch::Skip)
        })
        .count();
    let approved: HashSet<_> = preview.rules.combine.iter().map(VibePath::slug).collect();
    preview.collisions = targets
        .into_iter()
        .filter_map(|(slug, (path, count))| {
            (count > 1 && !approved.contains(&slug)).then_some(path)
        })
        .collect();
    let present: HashSet<&str> = discovery
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    preview.previously_present = profile
        .paths
        .into_iter()
        .filter(|path| !present.contains(path.as_str()))
        .collect();
    Ok(CollectionPlan {
        preview,
        raw_profile,
        files,
    })
}

/// Apply the exact preview. Read and hash eligible files before taking the
/// write lock, then verify both the folder inventory and relevant catalog state.
pub fn apply_collection(
    library: &Library,
    plan: &CollectionPlan,
    backup_folder: &Path,
    on_commit: impl FnOnce(&Library, &[Vibe], &[(TrackId, VibeId)]) -> Result<(), CoreError>,
) -> Result<CollectionImportResult, CoreError> {
    if !plan.preview.issues.is_empty() || !plan.preview.collisions.is_empty() {
        return Err(fail(
            "Resolve the folder mappings in the preview before importing.",
        ));
    }
    if plan.preview.blocked_paths > 0 {
        return Err(fail(
            "Some source paths couldn't be read. Review the files and refresh the preview.",
        ));
    }
    let root = Path::new(&plan.preview.root);
    let rules = &plan.preview.rules;
    if backup_folder.starts_with(root) {
        return Err(fail(
            "Choose a collection outside the library backup folder's parent tree.",
        ));
    }
    if plan_collection(library, root, Some(rules.clone()))? != *plan {
        return Err(CoreError::CollectionChanged);
    }
    let previous = decode_profile(plan.raw_profile.as_deref())?;
    let mut profile = Profile {
        rules: rules.clone(),
        paths: plan
            .files
            .iter()
            .map(|entry| entry.source.path.clone())
            .collect(),
        destinations: BTreeMap::new(),
    };
    let chosen = plan
        .preview
        .folders
        .iter()
        .filter(|folder| {
            folder.destination.is_some()
                && matches!(
                    folder.action,
                    FolderAction::Vibe { .. } | FolderAction::Existing { .. }
                )
        })
        .collect::<Vec<_>>();
    for folder in &chosen {
        if let Some(id) = folder.existing {
            profile.destinations.insert(folder.relative.clone(), id);
        }
    }
    let needs_read = plan
        .files
        .iter()
        .filter(|file| file.needs_read())
        .collect::<Vec<_>>();
    let recovered = plan
        .files
        .iter()
        .filter_map(|file| {
            file.stored
                .as_ref()
                .filter(|stored| stored.missing_since.is_some())
                .map(|stored| stored.id)
        })
        .collect::<Vec<_>>();
    if plan.raw_profile.is_some()
        && previous == profile
        && chosen.iter().all(|folder| folder.existing.is_some())
        && needs_read.is_empty()
        && recovered.is_empty()
        && plan.preview.assignments == 0
    {
        return Ok(CollectionImportResult {
            indexed: 0,
            assigned: 0,
            saved_rules: false,
            backup: None,
            warnings: Vec::new(),
        });
    }

    let reads = needs_read
        .par_iter()
        .map(|file| read_file(&file.source))
        .collect::<Vec<_>>();
    let (ready, findings): (Vec<_>, Vec<_>) = reads.into_iter().unzip();
    let warnings: Vec<_> = findings.into_iter().flatten().collect();
    let unreadable: Vec<_> = warnings
        .iter()
        .filter(|failure| !is_readable(Path::new(&failure.path)))
        .map(|failure| format!("{} · {}", failure.path, failure.reason))
        .collect();
    if !unreadable.is_empty() {
        return Err(fail(format!(
            "Some files could not be opened. Refresh the preview or skip their branches.\n{}",
            unreadable.join("\n")
        )));
    }
    let excluded = library.set_folders()?;
    let discovery = walk_collection(root, &excluded)?;
    std::fs::create_dir_all(backup_folder)
        .map_err(|err| fail(format!("Couldn't prepare a library backup. {err}")))?;
    let backup = Builder::new()
        .prefix("collection-")
        .suffix(".sqlite")
        .tempfile_in(backup_folder)
        .map_err(|err| fail(format!("Couldn't prepare a library backup. {err}")))?;
    library.backup_to(backup.path())?;

    let (mut result, backup) = library.transaction(|library| {
        if library.set_folders()? != excluded
            || plan_from(library, discovery, Some(rules.clone()))? != *plan
        {
            return Err(CoreError::CollectionChanged);
        }
        let saved =
            library.upsert_read_batch(&ready, true, overtone_audio::tags::READER_VERSION)?;
        library.set_missing(&recovered, None)?;
        let recorded: HashMap<_, _> = ready
            .iter()
            .zip(&saved)
            .map(|(track, (id, _))| (track.path.as_str(), *id))
            .collect();

        let mut destinations = HashMap::<String, VibeId>::new();
        let mut created = Vec::new();
        for folder in chosen {
            let path = folder.destination.as_ref().expect("filtered destination");
            let slug = path.slug();
            let id = if let Some(id) = folder.existing.or_else(|| destinations.get(&slug).copied())
            {
                id
            } else {
                let vibe = library.create_vibe(path)?;
                let id = vibe.id;
                created.push(vibe);
                id
            };
            profile.destinations.insert(folder.relative.clone(), id);
            destinations.insert(slug, id);
        }
        let saved_rules = plan.raw_profile.is_none() || previous != profile;
        let encoded = serde_json::to_string(&profile)
            .map_err(|err| fail(format!("Couldn't save the collection rules. {err}")))?;
        library.save_collection_profile(&plan.preview.root, &encoded)?;
        let mut assignments = Vec::new();
        let mut groups = BTreeMap::<VibeId, Vec<TrackId>>::new();
        for file in &plan.files {
            let id = recorded
                .get(file.source.path.as_str())
                .copied()
                .or_else(|| file.stored.as_ref().map(|file| file.id))
                .ok_or_else(|| fail("An approved track could not be indexed."))?;
            for dest in &file.destinations {
                let vibe = dest
                    .id
                    .or_else(|| destinations.get(&dest.path.slug()).copied())
                    .ok_or_else(|| fail("An approved destination could not be created."))?;
                if file.removed.contains(&vibe) {
                    continue;
                }
                let add = file.needs_assignment(dest);
                if add {
                    groups.entry(vibe).or_default().push(id);
                    assignments.push((id, vibe));
                }
                library.record_collection_assignment(
                    &plan.preview.root,
                    &file.folder,
                    id,
                    vibe,
                    add,
                )?;
            }
        }
        for (vibe, tracks) in groups {
            library.assign_vibe(&tracks, vibe)?;
        }
        on_commit(library, &created, &assignments)?;
        // Keep the backup before committing, so a backup failure rolls back all writes.
        let (_, backup) = backup
            .keep()
            .map_err(|err| fail(format!("Couldn't keep the library backup. {err}")))?;
        Ok((
            CollectionImportResult {
                indexed: saved
                    .iter()
                    .filter(|(_, outcome)| *outcome != UpsertOutcome::Unchanged)
                    .count(),
                assigned: assignments.len(),
                saved_rules,
                backup: None,
                warnings,
            },
            backup,
        ))
    })?;
    result.backup = Some(backup.to_string_lossy().into_owned());
    Ok(result)
}

#[cfg(test)]
mod tests;
