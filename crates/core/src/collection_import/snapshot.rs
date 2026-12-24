//! What the selected sources held when they were last read.
//!
//! Reading takes most of the time a preview needs, so a review keeps its
//! snapshots while the DJ edits rules. Applying an import always reads again.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use overtone_library::Library;
use overtone_model::VibePath;

use crate::CoreError;
use crate::scan::{CollectionFiles, FoundFile, ScanFailure, walk_collection};

use super::batch::plan_batch;
use super::dj_sources;
use super::{CollectionBatchPlan, CollectionSource, fail};

pub(super) const REKORDBOX_PREFIX: &str = "rekordbox:";

/// One crate or playlist, with each reference resolved once.
pub(super) struct ScannedGroup {
    pub key: String,
    pub labels: Vec<String>,
    /// Overtone wrote this group when it synced your vibes.
    pub exported: bool,
    pub files: BTreeMap<String, FoundFile>,
    pub unavailable: Vec<ScanFailure>,
}

pub(super) enum Snapshot {
    Folder(CollectionFiles),
    Playlist {
        groups: Vec<ScannedGroup>,
        notices: Vec<String>,
    },
}

/// Snapshots of the sources in the current review.
#[derive(Default)]
pub struct CollectionScan {
    excluded: Vec<String>,
    sources: HashMap<String, Snapshot>,
}

impl CollectionScan {
    /// Plan an import, reading only sources that aren't in this scan yet.
    /// Set `rescan` to read all of them again.
    pub fn plan(
        &mut self,
        library: &Library,
        mut sources: Vec<CollectionSource>,
        combine_folders: Vec<VibePath>,
        rescan: bool,
    ) -> Result<CollectionBatchPlan, CoreError> {
        let excluded = library.set_folders()?;
        if rescan {
            self.sources.clear();
        }
        self.read(&mut sources, &excluded)?;
        plan_batch(library, sources, self, combine_folders)
    }

    pub(super) fn read(
        &mut self,
        sources: &mut [CollectionSource],
        excluded: &[String],
    ) -> Result<(), CoreError> {
        if sources.is_empty() {
            return Err(fail("Add at least one collection source."));
        }
        if self.excluded != excluded {
            self.sources.clear();
            self.excluded = excluded.to_vec();
        }
        let mut selected = HashSet::new();
        for source in sources {
            canonicalize(source)?;
            let key = source_key(source);
            if !selected.insert(key.clone()) {
                return Err(fail(format!("The same source was selected twice · {key}")));
            }
            if let Entry::Vacant(entry) = self.sources.entry(key) {
                entry.insert(read_source(source, excluded)?);
            }
        }
        self.sources.retain(|key, _| selected.contains(key));
        Ok(())
    }

    pub(super) fn get(&self, source: &CollectionSource) -> &Snapshot {
        &self.sources[&source_key(source)]
    }
}

/// The name a source's saved rules are stored under.
pub(super) fn source_key(source: &CollectionSource) -> String {
    match source {
        CollectionSource::Folder { path, .. } => path.clone(),
        CollectionSource::Serato { path, .. } => format!("serato:{path}"),
        CollectionSource::Rekordbox { path, .. } => format!("{REKORDBOX_PREFIX}{path}"),
    }
}

fn canonicalize(source: &mut CollectionSource) -> Result<(), CoreError> {
    let serato = matches!(source, CollectionSource::Serato { .. });
    let (CollectionSource::Folder { path, .. }
    | CollectionSource::Serato { path, .. }
    | CollectionSource::Rekordbox { path, .. }) = source;
    let canonical = std::fs::canonicalize(&*path).map_err(|err| fail(format!("{path} · {err}")))?;
    if serato && !canonical.ends_with("Subcrates") {
        return Err(fail("Choose Serato’s Subcrates folder."));
    }
    canonical
        .to_str()
        .ok_or_else(|| fail("The source path is not valid UTF-8."))?
        .clone_into(path);
    Ok(())
}

fn read_source(source: &CollectionSource, excluded: &[String]) -> Result<Snapshot, CoreError> {
    if let CollectionSource::Folder { path, .. } = source {
        return Ok(Snapshot::Folder(walk_collection(
            Path::new(path),
            excluded,
        )?));
    }
    let (groups, notices) = dj_sources::read(source)?;
    // A track often sits in several groups, so look each file up once.
    let mut resolved = HashMap::new();
    let groups = groups
        .into_iter()
        .map(|(key, group)| {
            let mut files = BTreeMap::new();
            let mut unavailable = Vec::new();
            for reference in group.references {
                match resolved
                    .entry(reference)
                    .or_insert_with_key(|reference| dj_sources::resolve(reference, excluded))
                {
                    Ok(file) => {
                        files.insert(file.path.clone(), file.clone());
                    }
                    Err(failure) => unavailable.push(failure.clone()),
                }
            }
            ScannedGroup {
                key,
                exported: dj_sources::is_export(&group.labels),
                labels: group.labels,
                files,
                unavailable,
            }
        })
        .collect();
    Ok(Snapshot::Playlist { groups, notices })
}
