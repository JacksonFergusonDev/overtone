//! Read explicit DJ group memberships from selected files or directories.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::CoreError;
use crate::scan::{FoundFile, ScanFailure};

use super::{CollectionSource, fail};

#[cfg_attr(not(feature = "dj-sync"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Reference {
    Path(PathBuf),
    Missing(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Group {
    pub labels: Vec<String>,
    pub references: BTreeSet<Reference>,
}

pub(super) type Groups = BTreeMap<String, Group>;

/// Whether Overtone wrote this group itself. Syncing puts every vibe under one
/// top-level crate or playlist folder that Overtone owns.
pub(super) fn is_export(labels: &[String]) -> bool {
    #[cfg(feature = "dj-sync")]
    {
        labels
            .first()
            .is_some_and(|label| label == crate::sync::ROOT_FOLDER)
    }
    #[cfg(not(feature = "dj-sync"))]
    {
        let _ = labels;
        false
    }
}

pub(super) fn read(source: &CollectionSource) -> Result<(Groups, Vec<String>), CoreError> {
    #[cfg(feature = "dj-sync")]
    {
        match source {
            CollectionSource::Serato { path, .. } => read_serato(Path::new(path)),
            CollectionSource::Rekordbox { path, .. } => {
                Ok((read_rekordbox(Path::new(path))?, Vec::new()))
            }
            CollectionSource::Folder { .. } => unreachable!("expected a DJ source"),
        }
    }
    #[cfg(not(feature = "dj-sync"))]
    {
        let _ = source;
        Err(fail(
            "DJ collection sources are unavailable on this platform.",
        ))
    }
}

#[cfg(feature = "dj-sync")]
fn read_serato(path: &Path) -> Result<(Groups, Vec<String>), CoreError> {
    use overtone_sync_serato::{CrateFile, absolute_path_for, parse_crate_filename};

    let dir = path.parent().unwrap_or(path);
    let source_error = |err: std::io::Error| fail(format!("{} · {err}", path.display()));
    let mut groups = Groups::new();
    for entry in std::fs::read_dir(path).map_err(source_error)? {
        let entry = entry.map_err(source_error)?;
        let filename = entry.file_name();
        let Some((name, labels)) = filename
            .to_str()
            // macOS adds a `._` companion to each file on exFAT and FAT drives.
            .filter(|name| !name.starts_with('.'))
            .and_then(|name| Some((name, parse_crate_filename(name)?)))
        else {
            continue;
        };
        let file = std::fs::read(entry.path()).map_err(source_error)?;
        let paths = CrateFile::parse(&file)
            .and_then(|file| file.track_paths())
            .map_err(|err| fail(format!("{name} · {err}")))?;
        let references = paths
            .iter()
            .map(|path| Reference::Path(absolute_path_for(dir, path, Path::new(""))))
            .collect();
        groups.insert(name.to_owned(), Group { labels, references });
    }
    let notices = if dir.join(overtone_sync_serato::SMART_CRATES_DIR).is_dir() {
        vec!["Serato smart crate rules are outside this import.".to_owned()]
    } else {
        Vec::new()
    };
    Ok((groups, notices))
}

#[cfg(feature = "dj-sync")]
fn read_rekordbox(path: &Path) -> Result<Groups, CoreError> {
    use overtone_sync_rekordbox::{PlaylistNode, parse_playlist_xml};

    fn collect(
        groups: &mut Groups,
        nodes: Vec<PlaylistNode>,
        tracks: &BTreeMap<u32, PathBuf>,
        parent: &mut Vec<String>,
    ) -> Result<(), CoreError> {
        for node in nodes {
            parent.push(node.name().to_owned());
            match node {
                PlaylistNode::Folder { children, .. } => collect(groups, children, tracks, parent)?,
                PlaylistNode::Playlist { track_ids, .. } => {
                    let key = serde_json::to_string(parent).map_err(|err| fail(err.to_string()))?;
                    let label = parent.join(" / ");
                    let references = track_ids
                        .into_iter()
                        .map(|id| {
                            tracks
                                .get(&id)
                                .filter(|path| !path.as_os_str().is_empty())
                                .cloned()
                                .map_or_else(
                                    || Reference::Missing(format!("Rekordbox track {id}")),
                                    Reference::Path,
                                )
                        })
                        .collect();
                    if groups
                        .insert(
                            key,
                            Group {
                                labels: parent.clone(),
                                references,
                            },
                        )
                        .is_some()
                    {
                        return Err(fail(format!(
                            "Rekordbox contains more than one playlist at {label}. Give them distinct names and export again."
                        )));
                    }
                }
            }
            parent.pop();
        }
        Ok(())
    }

    let xml =
        std::fs::read_to_string(path).map_err(|err| fail(format!("{} · {err}", path.display())))?;
    let doc =
        parse_playlist_xml(&xml).map_err(|err| fail(format!("{} · {err}", path.display())))?;
    let mut tracks = BTreeMap::new();
    for track in doc.tracks {
        if tracks.insert(track.track_id, track.location).is_some() {
            return Err(fail(format!(
                "Rekordbox TrackID {} appears more than once.",
                track.track_id
            )));
        }
    }
    let mut groups = Groups::new();
    collect(&mut groups, doc.playlists, &tracks, &mut Vec::new())?;
    Ok(groups)
}

pub(super) fn resolve(
    reference: &Reference,
    excluded: &[String],
) -> Result<FoundFile, ScanFailure> {
    let path = match reference {
        Reference::Path(path) => path,
        Reference::Missing(label) => {
            return Err(ScanFailure::new(
                Path::new(label),
                "the playlist references a track with no usable local location in the XML collection",
            ));
        }
    };
    if !path.is_absolute() {
        return Err(ScanFailure::new(
            path,
            "expected an absolute audio file path",
        ));
    }
    let file = crate::scan::inspect_audio_file(path)?;
    if excluded
        .iter()
        .any(|folder| Path::new(&file.path).starts_with(folder))
    {
        return Err(ScanFailure::new(path, "this file belongs to a Sets folder"));
    }
    if !crate::scan::is_readable(Path::new(&file.path)) {
        return Err(ScanFailure::new(
            path,
            "audio file cannot be opened for reading",
        ));
    }
    Ok(file)
}
