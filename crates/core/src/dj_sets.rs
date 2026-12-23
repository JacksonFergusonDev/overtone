//! Folder-backed recordings. They never acquire track IDs or enter DJ sync.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use overtone_audio::analysis::dj_set::{analyze_set, preview_waveform, read_set_tags};
use overtone_audio::tags::read_metadata;
use overtone_ffmpeg::Ffmpeg;
use overtone_library::Library;
use overtone_model::{
    AudioProperties, SetAnalysis, SetChapter, TrackTags, UnixMillis, is_audio_extension,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;
use crate::scan::{unix_millis, walk_collection};

const SET_ANALYZER_VERSION: u32 = 3;
const CATALOG_CACHE: &str = "dj_sets.catalog.v3";

mod cue;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DjSet {
    pub path: String,
    pub folder: String,
    pub relative_path: String,
    pub title: String,
    pub properties: AudioProperties,
    pub tags: TrackTags,
    pub added_at: UnixMillis,
    pub modified_at: UnixMillis,
    pub revision: String,
    pub chapters: Vec<SetChapter>,
    pub chapters_from_cue: bool,
    pub source_url: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[ts(export)]
pub struct SetCatalog {
    pub folders: Vec<String>,
    pub recordings: Vec<DjSet>,
    pub unavailable: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Revision {
    bytes: u64,
    modified_at: UnixMillis,
    #[cfg(unix)]
    file_change: (u64, i64, i64),
}

#[derive(Serialize, Deserialize)]
struct CachedAnalysis {
    version: u32,
    revision: Revision,
    analysis: SetAnalysis,
}

fn revision(path: &Path) -> Result<Revision, CoreError> {
    let meta = std::fs::metadata(path)
        .map_err(|err| CoreError::Sets(format!("Couldn't read {}: {err}", path.display())))?;
    Ok(file_revision(&meta))
}

fn file_revision(meta: &std::fs::Metadata) -> Revision {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Revision {
        bytes: meta.len(),
        modified_at: meta.modified().map_or(0, unix_millis),
        #[cfg(unix)]
        file_change: (meta.ino(), meta.ctime(), meta.ctime_nsec()),
    }
}

impl Revision {
    fn key(&self) -> String {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        self.hash(&mut hash);
        format!("{:016x}", hash.finish())
    }
}

pub fn revision_key(path: &Path) -> Result<String, CoreError> {
    Ok(revision(path)?.key())
}

pub fn add_folder(library: &Library, path: &Path) -> Result<(), CoreError> {
    let canonical = std::fs::canonicalize(path)
        .ok()
        .filter(|canonical| canonical.is_dir())
        .ok_or_else(|| CoreError::Sets("Choose an accessible folder for DJ sets.".to_owned()))?;
    let root = canonical
        .to_str()
        .ok_or_else(|| CoreError::Sets("The folder path is not valid UTF-8.".to_owned()))?;
    library.transaction(|library| {
        let mut folders = library.set_folders()?;
        if folders.iter().any(|folder| folder == root) {
            return Ok(());
        }
        if !library.file_states_under(root)?.is_empty() {
            return Err(CoreError::Sets(
                "This folder contains files already indexed in the DJ Library. Choose a folder dedicated to DJ sets before those files are scanned.".to_owned(),
            ));
        }
        folders.push(root.to_owned());
        library.save_set_folders(&folders)?;
        Ok(())
    })
}

pub fn remove_folder(library: &Library, path: &str) -> Result<(), CoreError> {
    library.transaction(|library| {
        let mut folders = library.set_folders()?;
        folders.retain(|folder| folder != path);
        library.save_set_folders(&folders)?;
        Ok(())
    })
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct CatalogEntry {
    revision: Revision,
    cue_revision: Option<Revision>,
    recording: DjSet,
}

pub fn catalog(library: &Library) -> Result<SetCatalog, CoreError> {
    let folders = library.set_folders()?;
    let mut cached: HashMap<String, CatalogEntry> =
        library.setting(CATALOG_CACHE)?.unwrap_or_default();
    let mut catalog = SetCatalog {
        folders,
        ..SetCatalog::default()
    };
    let mut seen = HashSet::new();
    let mut updated = false;
    let now = SystemTime::now();
    for root in &catalog.folders {
        let Ok(walk) = walk_collection(Path::new(root), &[]) else {
            catalog.unavailable.push(root.clone());
            continue;
        };
        // If a symlink replaced a root, require the user to re-add it.
        if walk.root != *root {
            catalog.unavailable.push(root.clone());
            continue;
        }
        for file in walk.files {
            let changed = file.modified_at >= unix_millis(now - Duration::from_secs(5))
                && file.modified_at <= unix_millis(now + Duration::from_secs(3600));
            if !seen.insert(file.path.clone()) {
                continue;
            }
            if file.file_size == 0 || changed {
                if let Some(entry) = cached.get(&file.path) {
                    catalog.recordings.push(entry.recording.clone());
                }
                continue;
            }
            let Ok(revision) = revision(Path::new(&file.path)) else {
                continue;
            };
            let cue_path = Path::new(&file.path).with_extension("cue");
            let cue_revision = cue_path
                .symlink_metadata()
                .ok()
                .filter(std::fs::Metadata::is_file)
                .map(|meta| file_revision(&meta));
            let entry = cached.get(&file.path);
            let set = if let Some(entry) = entry.filter(|entry| {
                entry.revision == revision
                    && entry.cue_revision == cue_revision
                    && entry.recording.folder == *root
            }) {
                entry.recording.clone()
            } else {
                let added_at =
                    entry.map_or_else(|| unix_millis(now), |entry| entry.recording.added_at);
                let set = recording(root, file.path.clone(), added_at, &revision, &cue_path);
                cached.insert(
                    file.path,
                    CatalogEntry {
                        revision,
                        cue_revision,
                        recording: set.clone(),
                    },
                );
                updated = true;
                set
            };
            catalog.recordings.push(set);
        }
    }
    let before = cached.len();
    cached.retain(|path, _| {
        catalog
            .folders
            .iter()
            .any(|folder| Path::new(path).starts_with(folder))
    });
    if updated || cached.len() != before {
        library.set_setting(CATALOG_CACHE, &cached)?;
    }
    catalog.recordings.sort_by(|a, b| {
        b.added_at
            .cmp(&a.added_at)
            .then(b.modified_at.cmp(&a.modified_at))
            .then(a.path.cmp(&b.path))
    });
    Ok(catalog)
}

fn recording(
    root: &str,
    path: String,
    added_at: UnixMillis,
    revision: &Revision,
    cue_path: &Path,
) -> DjSet {
    let file = Path::new(&path);
    let mut embedded = read_set_tags(file);
    let mut chapters_from_cue = false;
    if embedded.chapters.is_empty() {
        embedded.chapters = cue::chapters(cue_path, file);
        chapters_from_cue = !embedded.chapters.is_empty();
    }
    let meta = read_metadata(file).unwrap_or_default();
    let relative_path = file
        .strip_prefix(root)
        .unwrap_or(file)
        .to_string_lossy()
        .into_owned();
    let title = meta.tags.title.clone().unwrap_or_else(|| {
        file.file_stem().map_or_else(
            || relative_path.clone(),
            |stem| stem.to_string_lossy().into_owned(),
        )
    });
    DjSet {
        path,
        folder: root.to_owned(),
        relative_path,
        title,
        properties: meta.properties,
        tags: meta.tags,
        added_at,
        modified_at: revision.modified_at,
        revision: revision.key(),
        chapters: embedded.chapters,
        chapters_from_cue,
        source_url: embedded.source_url,
        description: embedded.description,
    }
}

pub fn set_path(folders: &[String], path: &str) -> Result<PathBuf, CoreError> {
    let source = Path::new(path);
    let allowed = source.is_absolute()
        && source
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(is_audio_extension)
        && folders.iter().any(|root| source.starts_with(root))
        && source.is_file()
        && std::fs::canonicalize(source).is_ok_and(|resolved| resolved == source);
    allowed.then(|| source.to_path_buf()).ok_or_else(|| {
        CoreError::Sets(
            "This set is outside the configured folders or the file is unavailable.".to_owned(),
        )
    })
}

fn cached_analysis(
    library: &Library,
    key: &str,
    revision: &Revision,
) -> Result<Option<SetAnalysis>, CoreError> {
    Ok(library
        .setting::<CachedAnalysis>(key)?
        .filter(|cached| cached.version == SET_ANALYZER_VERSION && cached.revision == *revision)
        .map(|cached| cached.analysis))
}

pub fn waveform_preview(
    library: &Library,
    requested_path: &str,
) -> Result<Option<Vec<[f32; 2]>>, CoreError> {
    let source = set_path(&library.set_folders()?, requested_path)?;
    let before = revision(&source)?;
    let key = format!("dj_sets.analysis:{requested_path}");
    if let Some(cached) = cached_analysis(library, &key, &before)? {
        return Ok(Some(cached.waveform));
    }
    let waveform = preview_waveform(&source)?;
    Ok(if revision(&source)? == before {
        waveform
    } else {
        None
    })
}

pub fn analysis(library: &Library, requested_path: &str) -> Result<SetAnalysis, CoreError> {
    let source = set_path(&library.set_folders()?, requested_path)?;
    let before = revision(&source)?;
    let key = format!("dj_sets.analysis:{requested_path}");
    if let Some(cached) = cached_analysis(library, &key, &before)? {
        return Ok(cached);
    }
    let report = analyze_set(&source, Ffmpeg::locate().ok().as_ref())?;
    if revision(&source)? != before {
        return Err(CoreError::Sets(
            "The recording changed during analysis. Refresh and try again.".to_owned(),
        ));
    }
    library.set_setting(
        &key,
        &CachedAnalysis {
            version: SET_ANALYZER_VERSION,
            revision: before,
            analysis: report.clone(),
        },
    )?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use overtone_testkit::{Fixture, Signal, write_fixture};
    use tempfile::TempDir;

    #[test]
    fn excludes_nested_sets_from_scan_and_direct_import() {
        let dir = TempDir::new().unwrap();
        let music = dir.path().join("Music");
        let sets = music.join("Sets");
        std::fs::create_dir_all(&sets).unwrap();
        let recording = sets.join("Mix.wav");
        let track = music.join("Track.wav");
        let signal = Signal {
            seconds: 0.05,
            ..Signal::cd(18_000.0)
        };
        for path in [&track, &recording] {
            write_fixture(path, &signal, Fixture::Wav { bits: 16 }).unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
                .unwrap();
        }
        let mut library = Library::open_in_memory().unwrap();
        crate::scan::add_root(&library, &music).unwrap();
        add_folder(&library, &sets).unwrap();
        crate::scan::scan_library(&mut library, &|_| {}).unwrap();
        crate::scan::import_paths(&mut library, std::slice::from_ref(&recording)).unwrap();

        let indexed = |path: &Path| {
            library
                .track_by_path(std::fs::canonicalize(path).unwrap().to_str().unwrap())
                .unwrap()
                .is_some()
        };
        assert!(indexed(&track));
        assert!(!indexed(&recording));
        let catalog = catalog(&library).unwrap();
        assert_eq!(catalog.recordings.len(), 1);
        let item = &catalog.recordings[0];
        assert_eq!(item.title, "Mix");
        let analyzed = analysis(&library, &item.path).unwrap();
        assert!(analyzed.duration_sec > 0.0);
        assert!(!analyzed.waveform.is_empty());
        assert_eq!(analysis(&library, &item.path).unwrap(), analyzed);
        assert_eq!(
            waveform_preview(&library, &item.path).unwrap(),
            Some(analyzed.waveform)
        );
        assert!(set_path(&catalog.folders, track.to_str().unwrap()).is_err());
        remove_folder(&library, &item.folder).unwrap();
        assert!(recording.is_file());
        assert!(set_path(&library.set_folders().unwrap(), &item.path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn recognizes_same_size_replacement_with_preserved_mtime() {
        let dir = TempDir::new().unwrap();
        let library = Library::open_in_memory().unwrap();
        add_folder(&library, dir.path()).unwrap();
        let path = dir.path().join("Set.wav");
        let replacement = dir.path().join(".replacement");
        let signal = Signal {
            seconds: 0.05,
            ..Signal::cd(18_000.0)
        };
        for file in [&path, &replacement] {
            write_fixture(file, &signal, Fixture::Wav { bits: 16 }).unwrap();
            std::fs::File::options()
                .write(true)
                .open(file)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
                .unwrap();
        }
        let before = catalog(&library).unwrap().recordings.pop().unwrap();
        std::fs::rename(replacement, &path).unwrap();
        let after = catalog(&library).unwrap().recordings.pop().unwrap();
        assert_eq!(before.path, after.path);
        assert_eq!(before.modified_at, after.modified_at);
        assert_ne!(before.revision, after.revision);
    }
}
