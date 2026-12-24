//! Match DJ groups to vibes by canonical track identity.
//!
//! A target is any vibe a group could join: one already in the catalog, one a
//! folder would create, or one another DJ group was given. Names can explain
//! shared membership, but cannot establish file identity.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use overtone_model::{Vibe, VibeId, VibePath};

use super::{
    CollectionPlan, Destination, FolderAction, PlaylistAction, PlaylistMatch, PlaylistMatchBasis,
    source_parent,
};
use crate::genre::{comparison_label, genre_alias};

/// The least shared membership, in percent, that supports a suggestion.
const MIN_SHARED: usize = 60;
/// How far, in percentage points, the best target must lead the next one.
const MIN_LEAD: usize = 10;

struct GroupName {
    exact: Vec<String>,
    normalized: Vec<Option<&'static str>>,
}

impl GroupName {
    fn new<'a>(levels: impl Iterator<Item = &'a str>) -> Self {
        let exact: Vec<_> = levels.map(comparison_label).collect();
        let normalized = exact
            .iter()
            .map(|level| genre_alias(level).map(|(id, _)| id))
            .collect();
        Self { exact, normalized }
    }

    fn from_labels(labels: &[String]) -> Self {
        Self::new(labels.iter().map(String::as_str))
    }

    fn matches(&self, other: &Self) -> Option<PlaylistMatchBasis> {
        // A single crate can mirror a nested vibe. Require all levels
        // when the DJ supplied hierarchy on both sides.
        let start = if self.exact.len() == 1 {
            other.exact.len().checked_sub(1)?
        } else {
            0
        };
        if self.exact.len() != other.exact.len() - start {
            return None;
        }
        let mut basis = PlaylistMatchBasis::Name;
        for (i, name) in self.exact.iter().enumerate() {
            if name == &other.exact[start + i] {
                continue;
            }
            if self.normalized[i].is_none() || self.normalized[i] != other.normalized[start + i] {
                return None;
            }
            basis = PlaylistMatchBasis::GenreAlias;
        }
        Some(basis)
    }

    /// Compares only the innermost level, for groups filed under different
    /// parents in each place.
    fn same_leaf(&self, other: &Self) -> Option<PlaylistMatchBasis> {
        if self.exact.last()? == other.exact.last()? {
            return Some(PlaylistMatchBasis::Name);
        }
        let alias = (*self.normalized.last()?)?;
        (*other.normalized.last()? == Some(alias)).then_some(PlaylistMatchBasis::GenreAlias)
    }
}

/// One DJ group with its references resolved to files.
pub(super) struct GroupMembers<'a> {
    pub source: usize,
    pub labels: &'a [String],
    pub suggested: &'a str,
    pub paths: HashSet<&'a str>,
    pub unavailable: usize,
}

impl GroupMembers<'_> {
    fn total(&self) -> usize {
        self.paths.len() + self.unavailable
    }
}

struct Target {
    destination: Destination,
    /// The choice that sends a group here.
    action: PlaylistAction,
    names: Vec<GroupName>,
    flattened: Vec<GroupName>,
    direct: usize,
    branch: usize,
}

#[derive(Default)]
struct Membership {
    direct: Vec<usize>,
    branch: Vec<usize>,
}

fn insert(list: &mut Vec<usize>, target: usize) {
    if !list.contains(&target) {
        list.push(target);
    }
}

/// The vibes this import can reach, with the tracks each one would hold.
/// Built once for the whole batch. Each group only visits vibes that contain
/// its tracks. Skipped files never contribute evidence.
#[derive(Default)]
pub(super) struct VibeTargets<'a> {
    targets: Vec<Target>,
    by_slug: HashMap<String, usize>,
    folders: HashMap<(&'a str, &'a str), usize>,
    by_track: HashMap<&'a str, Membership>,
    folder_files: HashSet<&'a str>,
    skipped_folders: HashSet<PathBuf>,
}

impl<'a> VibeTargets<'a> {
    fn target(
        &mut self,
        destination: &Destination,
        action: impl FnOnce() -> PlaylistAction,
    ) -> usize {
        let next = self.targets.len();
        let index = *self.by_slug.entry(destination.path.slug()).or_insert(next);
        if index == next {
            let path = destination.path.segments().iter().map(String::as_str);
            self.targets.push(Target {
                destination: destination.clone(),
                action: action(),
                names: vec![GroupName::new(path)],
                flattened: Vec::new(),
                direct: 0,
                branch: 0,
            });
        }
        index
    }

    /// Add the catalog's vibes. Call this first, so that a folder mapped to an
    /// existing vibe joins it instead of standing beside it.
    pub(super) fn add_vibes(
        &mut self,
        vibes: impl Iterator<Item = &'a Vibe>,
        members: impl Iterator<Item = (&'a str, VibeId)>,
    ) {
        let mut ids = HashMap::new();
        for vibe in vibes {
            let destination = Destination {
                path: vibe.path.clone(),
                id: Some(vibe.id),
            };
            let index = self.target(&destination, || PlaylistAction::Existing {
                vibe_id: vibe.id,
            });
            ids.insert(vibe.id, index);
        }
        for (path, vibe) in members {
            if let Some(&index) = ids.get(&vibe) {
                insert(&mut self.by_track.entry(path).or_default().direct, index);
            }
        }
    }

    pub(super) fn add_folders(&mut self, plan: &'a CollectionPlan) {
        let root = plan.preview.root.as_str();
        let mut branches = HashMap::<&str, Vec<usize>>::new();
        for folder in &plan.preview.folders {
            let relative = folder.relative.as_str();
            let mut ancestors = branches
                .get(source_parent(relative))
                .cloned()
                .unwrap_or_default();
            match folder.action {
                FolderAction::Skip | FolderAction::IndexOnly => {
                    if folder.action == FolderAction::Skip {
                        self.skipped_folders.insert(Path::new(root).join(relative));
                    }
                    ancestors.clear();
                }
                FolderAction::Flatten { .. } => {
                    if let Some(&parent) = ancestors.last() {
                        // A literal crate path can include a flattened level.
                        self.targets[parent]
                            .flattened
                            .push(GroupName::new(relative.split('/')));
                        if folder.destination.is_some() {
                            self.folders.insert((root, relative), parent);
                        }
                    }
                }
                FolderAction::Vibe { .. } | FolderAction::Existing { .. } => {
                    if let Some(path) = &folder.destination {
                        let destination = Destination {
                            path: path.clone(),
                            id: folder.existing,
                        };
                        let index = self.target(&destination, || PlaylistAction::Folder {
                            root: root.to_owned(),
                            relative: relative.to_owned(),
                        });
                        self.targets[index]
                            .names
                            .push(GroupName::new(relative.split('/')));
                        self.folders.insert((root, relative), index);
                        insert(&mut ancestors, index);
                    }
                }
            }
            branches.insert(relative, ancestors);
        }
        for file in &plan.files {
            let path = file.source.path.as_str();
            self.folder_files.insert(path);
            let membership = self.by_track.entry(path).or_default();
            for destination in &file.destinations {
                if let Some(&index) = self.by_slug.get(&destination.path.slug()) {
                    insert(&mut membership.direct, index);
                }
            }
            // Tracks below a skipped level still belong to the branch above it.
            for &index in branches.get(file.folder.as_str()).into_iter().flatten() {
                insert(&mut membership.branch, index);
            }
        }
    }

    /// Record a group the DJ already mapped, so later groups can join it.
    pub(super) fn add_group(&mut self, group: &GroupMembers<'a>, destination: &Destination) {
        let index = self.target(destination, || PlaylistAction::New {
            path: destination.path.to_string(),
        });
        self.targets[index]
            .names
            .push(GroupName::from_labels(group.labels));
        for &path in &group.paths {
            insert(&mut self.by_track.entry(path).or_default().direct, index);
        }
    }

    /// Extend each membership to the enclosing vibes and count the totals.
    pub(super) fn finish(&mut self) {
        let enclosing: Vec<Vec<usize>> = self
            .targets
            .iter()
            .map(|target| {
                let slug = target.destination.path.slug();
                slug.char_indices()
                    .filter(|&(_, c)| c == '/')
                    .filter_map(|(end, _)| self.by_slug.get(&slug[..end]).copied())
                    .collect()
            })
            .collect();
        for membership in self.by_track.values_mut() {
            for &index in &membership.direct {
                self.targets[index].direct += 1;
                insert(&mut membership.branch, index);
            }
            for index in membership.branch.clone() {
                for &outer in &enclosing[index] {
                    insert(&mut membership.branch, outer);
                }
            }
            for &index in &membership.branch {
                self.targets[index].branch += 1;
            }
        }
    }

    pub(super) fn folder(&self, root: &str, relative: &str) -> Option<Destination> {
        let index = *self.folders.get(&(root, relative))?;
        Some(self.targets[index].destination.clone())
    }

    pub(super) fn contains(&self, path: &VibePath) -> bool {
        self.by_slug.contains_key(&path.slug())
    }

    pub(super) fn skipped(&self, path: &str) -> bool {
        !self.folder_files.contains(path)
            && Path::new(path)
                .parent()
                .is_some_and(|parent| self.skipped_folders.contains(parent))
    }

    pub(super) fn suggest(&self, group: &GroupMembers<'_>) -> Option<PlaylistMatch> {
        let mut direct = HashMap::<usize, usize>::new();
        let mut branches = HashMap::<usize, usize>::new();
        for membership in group.paths.iter().filter_map(|&p| self.by_track.get(p)) {
            for &target in &membership.direct {
                *direct.entry(target).or_default() += 1;
            }
            for &target in &membership.branch {
                *branches.entry(target).or_default() += 1;
            }
        }
        let total = group.total();
        let name = GroupName::from_labels(group.labels);
        let mut named = Vec::new();
        for (index, shared) in branches {
            let target = &self.targets[index];
            if let Some(basis) = target
                .names
                .iter()
                .chain(target.flattened.iter().filter(|_| group.labels.len() > 1))
                .filter_map(|other| name.matches(other))
                .min_by_key(|basis| *basis != PlaylistMatchBasis::Name)
            {
                // A crate can be a small selection from a large genre branch.
                // Require most of the crate to be in that branch.
                named.push((100 * shared / total, index, shared, basis));
            }
        }
        if named.iter().any(|&(score, ..)| score >= MIN_SHARED) {
            return self.best(named);
        }
        let scores = direct
            .into_iter()
            .map(|(index, shared)| {
                let target = &self.targets[index];
                let union = total + target.direct - shared;
                // The same tracks under the same last name are one group, even
                // when the levels above are organized differently.
                let basis = target
                    .names
                    .iter()
                    .filter_map(|other| name.same_leaf(other))
                    .min_by_key(|basis| *basis != PlaylistMatchBasis::Name)
                    .unwrap_or(PlaylistMatchBasis::Tracks);
                (100 * shared / union, index, shared, basis)
            })
            .collect();
        self.best(scores)
    }

    fn best(
        &self,
        mut scores: Vec<(usize, usize, usize, PlaylistMatchBasis)>,
    ) -> Option<PlaylistMatch> {
        scores.sort_unstable_by_key(|&(score, index, ..)| std::cmp::Reverse((score, index)));
        let &(score, index, shared, basis) = scores.first()?;
        if (basis == PlaylistMatchBasis::Tracks && shared < 2)
            || score < MIN_SHARED
            || scores
                .get(1)
                .is_some_and(|&(next, ..)| score - next < MIN_LEAD)
        {
            return None;
        }
        let target = &self.targets[index];
        Some(PlaylistMatch {
            basis,
            action: target.action.clone(),
            destination: target.destination.path.clone(),
            shared,
            vibe_tracks: if basis == PlaylistMatchBasis::Tracks {
                target.direct
            } else {
                target.branch
            },
        })
    }

    /// Pair undecided groups that appear in more than one DJ app under the
    /// same name with mostly the same tracks, so one new vibe can hold both.
    /// Returns a suggestion for each paired group, by its place in `groups`.
    pub(super) fn pair(&self, groups: &[&GroupMembers<'_>]) -> HashMap<usize, PlaylistMatch> {
        let names: Vec<_> = groups
            .iter()
            .map(|group| GroupName::from_labels(group.labels))
            .collect();
        let mut found = HashMap::<usize, PlaylistMatch>::new();
        for (first, group) in groups.iter().enumerate() {
            let Ok(path) = VibePath::parse(group.suggested) else {
                continue;
            };
            if found.contains_key(&first) || self.contains(&path) {
                continue;
            }
            let mut peers = Vec::new();
            for (other, peer) in groups.iter().enumerate().skip(first + 1) {
                if peer.source == group.source || found.contains_key(&other) {
                    continue;
                }
                // Either side may be the flat one.
                let Some(basis) = names[first]
                    .matches(&names[other])
                    .or_else(|| names[other].matches(&names[first]))
                    .or_else(|| names[first].same_leaf(&names[other]))
                else {
                    continue;
                };
                let shared = group.paths.intersection(&peer.paths).count();
                let union = group.total() + peer.total() - shared;
                if shared > 0 && 100 * shared / union >= MIN_SHARED {
                    peers.push((other, basis, shared));
                }
            }
            // Two candidates in the same app are a choice for the DJ.
            let sources: HashSet<_> = peers.iter().map(|&(i, ..)| groups[i].source).collect();
            let Some(&(nearest, basis, shared)) = peers.first() else {
                continue;
            };
            if sources.len() != peers.len() {
                continue;
            }
            let suggestion = |basis, shared, vibe_tracks| PlaylistMatch {
                basis,
                action: PlaylistAction::New {
                    path: path.to_string(),
                },
                destination: path.clone(),
                shared,
                vibe_tracks,
            };
            found.insert(first, suggestion(basis, shared, groups[nearest].total()));
            for (other, basis, shared) in peers {
                found.insert(other, suggestion(basis, shared, group.total()));
            }
        }
        found
    }
}
