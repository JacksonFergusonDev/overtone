//! Match DJ groups to the reviewed folder layout by canonical track identity.
//! Names can explain shared membership, but cannot establish file identity.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{
    CollectionPlan, Destination, FolderAction, PlaylistMatch, PlaylistMatchBasis, source_parent,
};
use crate::genre::{comparison_label, genre_alias};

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

    fn matches(&self, other: &Self) -> Option<PlaylistMatchBasis> {
        // A single crate can mirror a nested folder. Require all levels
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
}

struct FolderTarget {
    root: String,
    relative: String,
    destination: Destination,
    names: [GroupName; 2],
    flattened: Vec<GroupName>,
    direct: usize,
    branch: usize,
}

#[derive(Default)]
struct Membership {
    direct: Vec<usize>,
    branch: Vec<usize>,
}

/// The index is built once for the whole batch. Each playlist only visits
/// folders containing its tracks. Skipped files never contribute evidence.
#[derive(Default)]
pub(super) struct FolderEvidence<'a> {
    targets: Vec<FolderTarget>,
    mapped: HashMap<&'a str, HashMap<&'a str, usize>>,
    by_track: HashMap<&'a str, Membership>,
    skipped_folders: HashSet<PathBuf>,
}

impl<'a> FolderEvidence<'a> {
    pub(super) fn add(&mut self, plan: &'a CollectionPlan) {
        let mut branches = HashMap::<&str, Vec<usize>>::new();
        let mut direct = HashMap::new();
        for folder in &plan.preview.folders {
            let relative = folder.relative.as_str();
            let mut ancestors = branches
                .get(source_parent(relative))
                .cloned()
                .unwrap_or_default();
            match folder.action {
                FolderAction::Skip | FolderAction::IndexOnly => {
                    if folder.action == FolderAction::Skip {
                        self.skipped_folders
                            .insert(Path::new(&plan.preview.root).join(relative));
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
                            direct.insert(relative, parent);
                        }
                    }
                }
                FolderAction::Vibe { .. } | FolderAction::Existing { .. } => {
                    if let Some(path) = &folder.destination {
                        let target = self.targets.len();
                        direct.insert(relative, target);
                        ancestors.push(target);
                        self.targets.push(FolderTarget {
                            root: plan.preview.root.clone(),
                            relative: relative.to_owned(),
                            names: [
                                GroupName::new(relative.split('/')),
                                GroupName::new(path.segments().iter().map(String::as_str)),
                            ],
                            flattened: Vec::new(),
                            destination: Destination {
                                path: path.clone(),
                                id: folder.existing,
                            },
                            direct: 0,
                            branch: 0,
                        });
                    }
                }
            }
            branches.insert(relative, ancestors);
        }
        for file in &plan.files {
            let membership = self.by_track.entry(&file.source.path).or_default();
            if let Some(&target) = direct.get(file.folder.as_str()) {
                membership.direct.push(target);
                self.targets[target].direct += 1;
            }
            if let Some(ancestors) = branches.get(file.folder.as_str()) {
                for &target in ancestors {
                    membership.branch.push(target);
                    self.targets[target].branch += 1;
                }
            }
        }
        self.mapped.insert(&plan.preview.root, direct);
    }

    pub(super) fn destination(&self, root: &str, relative: &str) -> Option<Destination> {
        let index = *self.mapped.get(root)?.get(relative)?;
        Some(self.targets[index].destination.clone())
    }

    pub(super) fn skipped(&self, path: &str) -> bool {
        !self.by_track.contains_key(path)
            && Path::new(path)
                .parent()
                .is_some_and(|p| self.skipped_folders.contains(p))
    }

    pub(super) fn suggest(
        &self,
        labels: &[String],
        paths: &BTreeSet<String>,
        unavailable: usize,
    ) -> Option<PlaylistMatch> {
        let mut direct = HashMap::<usize, usize>::new();
        let mut branches = HashMap::<usize, usize>::new();
        for membership in paths
            .iter()
            .filter_map(|path| self.by_track.get(path.as_str()))
        {
            for &target in &membership.direct {
                *direct.entry(target).or_default() += 1;
            }
            for &target in &membership.branch {
                *branches.entry(target).or_default() += 1;
            }
        }
        let total = paths.len() + unavailable;
        let name = GroupName::new(labels.iter().map(String::as_str));
        let mut named = Vec::new();
        for (index, shared) in branches {
            let folder = &self.targets[index];
            if let Some(basis) = folder
                .names
                .iter()
                .chain(folder.flattened.iter().filter(|_| labels.len() > 1))
                .filter_map(|other| name.matches(other))
                .min_by_key(|basis| *basis != PlaylistMatchBasis::Name)
            {
                // A crate can be a small selection from a large genre branch.
                // Require most of the crate to be in that branch.
                named.push((100 * shared / total, index, shared, basis));
            }
        }
        if named.iter().any(|&(score, ..)| score >= 60) {
            return self.best(named);
        }
        let scores = direct
            .into_iter()
            .map(|(index, shared)| {
                let union = total + self.targets[index].direct - shared;
                (
                    100 * shared / union,
                    index,
                    shared,
                    PlaylistMatchBasis::Tracks,
                )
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
        let folder = &self.targets[index];
        let distinct = scores.iter().skip(1).find(|&&(_, other, ..)| {
            self.targets[other].destination.path.slug() != folder.destination.path.slug()
        });
        if (basis == PlaylistMatchBasis::Tracks && shared < 2)
            || score < 60
            || distinct.is_some_and(|&(next, ..)| score - next < 10)
        {
            return None;
        }
        Some(PlaylistMatch {
            basis,
            root: folder.root.clone(),
            relative: folder.relative.clone(),
            destination: folder.destination.path.clone(),
            shared,
            folder_tracks: if basis == PlaylistMatchBasis::Tracks {
                folder.direct
            } else {
                folder.branch
            },
        })
    }
}
