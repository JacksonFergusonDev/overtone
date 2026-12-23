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

const SET_ANALYZER_VERSION: u32 = 4;
const CATALOG_CACHE: &str = "dj_sets.catalog.v3";
/// Bytes hashed at the start, middle and end of a recording.
const SAMPLE_BYTES: u64 = 256 * 1024;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Revision {
    bytes: u64,
    modified_at: UnixMillis,
    /// Also changes when only attributes do, such as a Finder tag, so it says
    /// when to compare `sample` again and not that the recording changed.
    #[cfg(unix)]
    file_change: (u64, i64, i64),
    /// Hash of parts of the content. Empty in caches from before it existed
    /// and for cue sheets.
    #[serde(default)]
    sample: String,
}

#[derive(Serialize, Deserialize)]
struct CachedAnalysis {
    version: u32,
    revision: Revision,
    analysis: SetAnalysis,
}

/// The recording's revision. Reads no content if `known` still describes the
/// file.
fn revision(path: &Path, known: Option<&Revision>) -> Result<Revision, CoreError> {
    let meta = std::fs::metadata(path)
        .map_err(|err| CoreError::Sets(format!("Couldn't read {}: {err}", path.display())))?;
    let mut current = file_revision(&meta);
    if let Some(known) = known.filter(|known| !known.sample.is_empty()) {
        current.sample.clone_from(&known.sample);
        if current == *known {
            return Ok(current);
        }
    }
    // Keep a file that can't be opened in the catalog. Playing it says why.
    current.sample = content_sample(path, current.bytes).unwrap_or_default();
    Ok(current)
}

fn content_sample(path: &Path, bytes: u64) -> std::io::Result<String> {
    use std::hash::{DefaultHasher, Hasher};
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let mut hash = DefaultHasher::new();
    let mut part = Vec::new();
    let last = bytes.saturating_sub(SAMPLE_BYTES);
    for start in [0, last / 2, last] {
        file.seek(SeekFrom::Start(start))?;
        part.clear();
        file.by_ref().take(SAMPLE_BYTES).read_to_end(&mut part)?;
        hash.write(&part);
    }
    Ok(format!("{:016x}", hash.finish()))
}

fn file_revision(meta: &std::fs::Metadata) -> Revision {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Revision {
        bytes: meta.len(),
        modified_at: meta.modified().map_or(0, unix_millis),
        #[cfg(unix)]
        file_change: (meta.ino(), meta.ctime(), meta.ctime_nsec()),
        sample: String::new(),
    }
}

impl Revision {
    fn same_content(&self, other: &Self) -> bool {
        self.bytes == other.bytes
            && self.modified_at == other.modified_at
            && self.sample == other.sample
    }

    fn key(&self) -> String {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        (self.bytes, self.modified_at, &self.sample).hash(&mut hash);
        format!("{:016x}", hash.finish())
    }
}

pub fn revision_key(path: &Path) -> Result<String, CoreError> {
    Ok(revision(path, None)?.key())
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
        // Rows for files that have gone stay behind and don't hold the folder.
        if library
            .file_states_under(root)?
            .iter()
            .any(|file| file.missing_since.is_none())
        {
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
            let known = cached.get(&file.path).map(|entry| &entry.revision);
            let Ok(revision) = revision(Path::new(&file.path), known) else {
                continue;
            };
            let cue_path = Path::new(&file.path).with_extension("cue");
            let cue_revision = cue_path
                .symlink_metadata()
                .ok()
                .filter(std::fs::Metadata::is_file)
                .map(|meta| file_revision(&meta));
            let entry = cached.get_mut(&file.path);
            let added_at = entry
                .as_ref()
                .map_or_else(|| unix_millis(now), |entry| entry.recording.added_at);
            let set = if let Some(entry) = entry.filter(|entry| {
                entry.revision.same_content(&revision)
                    && entry.cue_revision == cue_revision
                    && entry.recording.folder == *root
            }) {
                if entry.revision != revision {
                    entry.revision = revision;
                    updated = true;
                }
                entry.recording.clone()
            } else {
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

/// The saved analysis of `source`, if it still applies, and the file's current
/// revision.
fn cached_analysis(
    library: &Library,
    key: &str,
    source: &Path,
) -> Result<(Option<SetAnalysis>, Revision), CoreError> {
    let cached = library
        .setting::<CachedAnalysis>(key)?
        .filter(|cached| cached.version == SET_ANALYZER_VERSION);
    let current = revision(source, cached.as_ref().map(|cached| &cached.revision))?;
    let Some(mut cached) = cached.filter(|cached| cached.revision.same_content(&current)) else {
        return Ok((None, current));
    };
    if cached.revision != current {
        cached.revision.clone_from(&current);
        library.set_setting(key, &cached)?;
    }
    Ok((Some(cached.analysis), current))
}

pub fn waveform_preview(
    library: &Library,
    requested_path: &str,
) -> Result<Option<Vec<[f32; 2]>>, CoreError> {
    let source = set_path(&library.set_folders()?, requested_path)?;
    let key = format!("dj_sets.analysis:{requested_path}");
    let (cached, before) = cached_analysis(library, &key, &source)?;
    if let Some(cached) = cached {
        return Ok(Some(cached.waveform));
    }
    let waveform = preview_waveform(&source)?;
    Ok(if revision(&source, Some(&before))?.same_content(&before) {
        waveform
    } else {
        None
    })
}

pub fn analysis(library: &Library, requested_path: &str) -> Result<SetAnalysis, CoreError> {
    let source = set_path(&library.set_folders()?, requested_path)?;
    let key = format!("dj_sets.analysis:{requested_path}");
    let (cached, before) = cached_analysis(library, &key, &source)?;
    if let Some(cached) = cached {
        return Ok(cached);
    }
    let report = analyze_set(&source, Ffmpeg::locate().ok().as_ref())?;
    if !revision(&source, Some(&before))?.same_content(&before) {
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
        for (file, seed) in [(&path, 1), (&replacement, 2)] {
            let signal = Signal { seed, ..signal };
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

    #[cfg(unix)]
    #[test]
    fn keeps_revision_and_analysis_when_only_attributes_change() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let library = Library::open_in_memory().unwrap();
        add_folder(&library, dir.path()).unwrap();
        let path = dir.path().join("Set.wav");
        let signal = Signal {
            seconds: 0.05,
            ..Signal::cd(18_000.0)
        };
        write_fixture(&path, &signal, Fixture::Wav { bits: 16 }).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
            .unwrap();
        let before = catalog(&library).unwrap().recordings.pop().unwrap();
        let key = format!("dj_sets.analysis:{}", before.path);
        let mut saved = CachedAnalysis {
            version: SET_ANALYZER_VERSION,
            revision: revision(Path::new(&before.path), None).unwrap(),
            analysis: analysis(&library, &before.path).unwrap(),
        };
        // A value no analysis gives shows whether the saved one is used.
        saved.analysis.bass_percent = -1.0;
        library.set_setting(&key, &saved).unwrap();

        // A new inode and change time, with the same bytes and modified time.
        let copy = dir.path().join(".copy");
        std::fs::copy(&path, &copy).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&copy)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
            .unwrap();
        std::fs::rename(&copy, &path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_ne!(
            revision(&path, None).unwrap().file_change,
            saved.revision.file_change
        );

        assert_eq!(
            catalog(&library).unwrap().recordings,
            std::slice::from_ref(&before)
        );
        assert_eq!(analysis(&library, &before.path).unwrap(), saved.analysis);
    }

    #[test]
    fn missing_library_tracks_do_not_hold_a_folder() {
        let dir = TempDir::new().unwrap();
        let sets = dir.path().join("Sets");
        std::fs::create_dir(&sets).unwrap();
        let track = sets.join("Mix.wav");
        let signal = Signal {
            seconds: 0.05,
            ..Signal::cd(18_000.0)
        };
        write_fixture(&track, &signal, Fixture::Wav { bits: 16 }).unwrap();
        let mut library = Library::open_in_memory().unwrap();
        crate::scan::import_paths(&mut library, std::slice::from_ref(&track)).unwrap();
        let path = std::fs::canonicalize(&track).unwrap();
        let id = library
            .track_by_path(path.to_str().unwrap())
            .unwrap()
            .expect("imported")
            .id;
        assert!(add_folder(&library, &sets).is_err());

        library.set_missing(&[id], Some(1)).unwrap();
        add_folder(&library, &sets).unwrap();
        assert_eq!(library.track(id).unwrap().missing_since, Some(1));
    }
}
