//! Library scanning: find audio files under the library's folders, read
//! and hash the new or changed ones, and record what disappeared.
//!
//! Scans are incremental. A file whose size and modification time match
//! its stored record is not opened at all, so rescanning a large, mostly
//! unchanged library costs one directory walk. New and changed files are
//! read in parallel, then saved in batches.
//!
//! The scanner opens audio files read-only and writes nothing but the
//! library database. Paths are stored exactly as the filesystem returns
//! them under the canonical root, and never change afterwards (see
//! `engineering/decisions/architecture-and-ui.md#library-model`).

#[cfg(test)]
mod tests;
mod walk;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use overtone_audio::AudioError;
use overtone_audio::hash::hash_payload;
use overtone_audio::tags::{FileMetadata, read_metadata};
use overtone_library::{Library, LibraryRoot, ScannedTrack, StoredFileState, UpsertOutcome};
use overtone_model::{AudioFormat, TrackId};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;
pub(crate) use walk::FoundFile;
pub(crate) use walk::unix_millis;
use walk::{RootWalk, is_at_or_under};

/// Files read and hashed between database saves. Large enough that the
/// per-transaction cost vanishes, small enough that an interrupted scan
/// keeps most of its work and progress stays smooth.
const SAVE_BATCH: usize = 500;

/// What a scan did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ScanReport {
    /// Files seen for the first time.
    pub added: u64,
    /// Known files whose size or modification time changed, re-read.
    pub updated: u64,
    /// Known files that matched their record and weren't opened.
    pub unchanged: u64,
    /// Tracks under a scanned folder whose file wasn't found. Their records,
    /// vibes, and reports are kept and flagged as missing.
    pub missing: u64,
    /// New or changed files left for a later scan because they were modified
    /// less than [`ScanOptions::min_age`] ago, so they may still be copying.
    #[serde(default)]
    pub deferred: u64,
    /// Files that couldn't be fully read. Tracks are still stored when the
    /// file exists; a failed hash just leaves `audio_hash` empty.
    pub failed: Vec<ScanFailure>,
    /// Library folders that couldn't be reached, such as an unplugged
    /// drive. Their tracks were left as they were, not marked missing.
    pub unavailable_roots: Vec<String>,
    /// The structural import check of new, changed, and not yet checked
    /// files, run after they are saved.
    pub import: crate::import_check::ImportCheckReport,
    /// Whether the scan was stopped before it finished. What it had read is
    /// saved, nothing was marked missing, and the next scan does the rest.
    #[serde(default)]
    pub cancelled: bool,
    pub elapsed_ms: u64,
}

/// One file the scan couldn't fully read, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ScanFailure {
    pub path: String,
    pub reason: String,
}

impl ScanFailure {
    pub(crate) fn new(path: &Path, reason: &str) -> Self {
        Self {
            path: path.to_string_lossy().into_owned(),
            reason: reason.to_owned(),
        }
    }
}

/// Progress updates, in phase order. Counts are cumulative within a scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum ScanProgress {
    /// Audio files found so far.
    Walking { found: u64 },
    /// New or changed files read and hashed, out of `total`.
    Processing { done: u64, total: u64 },
    /// Read files saved to the library, out of `total`.
    Saving { done: u64, total: u64 },
}

/// Adds `path` as a library folder, stored as its canonical absolute path
/// without a trailing slash, so track paths under it compare literally.
pub fn add_root(library: &Library, path: &Path) -> Result<LibraryRoot, CoreError> {
    let invalid = |reason: String| CoreError::InvalidRoot {
        path: path.to_path_buf(),
        reason,
    };
    let canonical = walk::canonical_dir(path).map_err(invalid)?;
    if library
        .set_folders()?
        .iter()
        .any(|folder| canonical.starts_with(folder))
    {
        return Err(invalid("this folder belongs to Sets".to_owned()));
    }
    let text = canonical
        .to_str()
        .ok_or_else(|| invalid("path is not valid UTF-8".to_owned()))?;
    Ok(library.add_root(text)?)
}

/// Options for a scan.
#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// Reread every file, even unchanged ones. Happens automatically for each
    /// file last read by an older version of the metadata reader.
    pub refresh: bool,
    /// Leave alone any new or changed file modified less than this long ago,
    /// so a file still being copied in is not read, hashed, and stored half
    /// written. Such files are counted as `deferred`, are never marked
    /// missing, and are picked up by the first scan after they settle. Zero
    /// (the default) reads everything, which is what the desktop app does.
    ///
    /// A modification time more than an hour in the future is treated as
    /// settled, so a file with a wrong date can't wait forever.
    pub min_age: Duration,
    /// Treat a folder that holds no audio file at all as unreachable when the
    /// library has tracks in it, instead of marking every one missing. On
    /// Linux an unplugged drive or a dropped network mount leaves its empty
    /// mount point behind. Off by default: on a Mac the folder disappears, and
    /// emptying a library folder there means what it says.
    pub empty_root_is_unavailable: bool,
    /// Report a file that can't be opened (no permission, or its disk is gone)
    /// without saving anything about it, so a later scan reads it once it can.
    /// Off by default: the track is saved with what is known and, until the
    /// file changes or tags are refreshed, stays that way. A person can ask
    /// for that in the app. Nobody is there to ask on a server.
    pub skip_unreadable: bool,
    /// Set to `true` to stop the scan. Files being read finish and are saved.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl ScanOptions {
    fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }
}

/// Scans every folder in the library.
pub fn scan_library(
    library: &mut Library,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> Result<ScanReport, CoreError> {
    scan_library_with(library, &ScanOptions::default(), on_progress)
}

/// [`scan_library`] with options.
pub fn scan_library_with(
    library: &mut Library,
    options: &ScanOptions,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> Result<ScanReport, CoreError> {
    let roots: Vec<PathBuf> = library
        .roots()?
        .into_iter()
        .map(|root| PathBuf::from(root.path))
        .collect();
    scan_roots_with(library, &roots, options, on_progress)
}

/// Scans `roots`, adding new files, refreshing changed ones, and marking
/// tracks whose files are gone as missing. `on_progress` may be called from
/// several threads at once.
pub fn scan_roots(
    library: &mut Library,
    roots: &[PathBuf],
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> Result<ScanReport, CoreError> {
    scan_roots_with(library, roots, &ScanOptions::default(), on_progress)
}

/// [`scan_roots`] with options.
pub fn scan_roots_with(
    library: &mut Library,
    roots: &[PathBuf],
    options: &ScanOptions,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> Result<ScanReport, CoreError> {
    let reader_version = overtone_audio::tags::READER_VERSION;
    let started = Instant::now();
    let mut report = ScanReport::default();
    // Another process can add a track while the folders are being walked, such
    // as a mirror pass. The walk may have missed its file.
    let newest_before_walk = library.newest_track_id()?;

    let excluded = library.set_folders()?;
    let mut walks = walk_all(roots, &excluded, on_progress, &mut report);
    if options.empty_root_is_unavailable {
        drop_emptied_roots(library, &mut walks, &mut report)?;
    }
    let mut stored = stored_states(library, &walks)?;
    // FLACs from conversions waiting for relocation aren't tracks yet.
    let waiting = library.pending_conversion_outputs()?;
    let found: Vec<&FoundFile> = unique_files(&walks)
        .into_iter()
        .filter(|file| !waiting.contains(&file.path))
        .collect();

    let now = unix_millis(SystemTime::now());
    let mut reappeared = Vec::new();
    let mut to_read = Vec::new();
    // Files skipped below keep the version that read them last, so the first
    // scan that can read them does.
    let mut refresh = options.refresh;
    for file in &found {
        let state = stored.get(file.path.as_str());
        let outdated = state.is_some_and(|state| state.reader_version < reader_version);
        match state {
            Some(state)
                if !options.refresh
                    && !outdated
                    && state.file_size == file.file_size
                    && state.modified_at == file.modified_at =>
            {
                report.unchanged += 1;
                if state.missing_since.is_some() {
                    reappeared.push(state.id);
                }
            }
            _ if is_unsettled(file, now, options.min_age) => report.deferred += 1,
            _ => {
                refresh |= outdated;
                to_read.push(*file);
            }
        }
    }
    library.set_missing(&reappeared, None)?;

    read_and_save(
        library,
        &to_read,
        &ReadOptions {
            refresh,
            skip_unreadable: options.skip_unreadable,
            is_cancelled: &|| options.is_cancelled(),
        },
        on_progress,
        &mut report,
    )?;
    if options.is_cancelled() {
        report.cancelled = true;
        report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        return Ok(report);
    }
    stored.retain(|_, state| state.id <= newest_before_walk);
    mark_missing(library, &walks, &found, &stored, &mut report)?;
    report.import = crate::import_check::check_pending(library)?;

    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

#[cfg(feature = "desktop-workflows")]
#[derive(Clone)]
pub(crate) struct CollectionFiles {
    pub root: String,
    pub folders: Vec<PathBuf>,
    pub files: Vec<FoundFile>,
    pub failures: Vec<ScanFailure>,
}

#[cfg(feature = "desktop-workflows")]
pub(crate) fn walk_collection(
    path: &Path,
    excluded: &[String],
) -> Result<CollectionFiles, CoreError> {
    let canonical = walk::canonical_dir(path).map_err(CoreError::Collection)?;
    let root = canonical
        .to_str()
        .ok_or_else(|| CoreError::Collection("The source path is not valid UTF-8.".to_owned()))?
        .to_owned();
    let mut folders = Vec::new();
    let Some(mut walk) =
        walk::walk_root_with_folders(&canonical, excluded, &mut |_| {}, &mut |folder| {
            folders.push(folder.to_path_buf());
        })
    else {
        return Err(CoreError::Collection(
            "Choose an accessible collection folder.".to_owned(),
        ));
    };
    walk.files.sort_by(|a, b| a.path.cmp(&b.path));
    walk.failures.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(CollectionFiles {
        root,
        folders,
        files: walk.files,
        failures: walk.failures,
    })
}

fn audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(overtone_model::is_audio_extension)
}

#[cfg(feature = "desktop-workflows")]
pub(crate) fn inspect_audio_file(path: &Path) -> Result<FoundFile, ScanFailure> {
    let canonical =
        std::fs::canonicalize(path).map_err(|err| ScanFailure::new(path, &err.to_string()))?;
    if !audio_path(&canonical) {
        return Err(ScanFailure::new(path, "unsupported audio file type"));
    }
    inspect_canonical_audio(&canonical)
}

fn inspect_canonical_audio(path: &Path) -> Result<FoundFile, ScanFailure> {
    let text = path
        .to_str()
        .ok_or_else(|| ScanFailure::new(path, "path is not valid UTF-8"))?;
    let meta = std::fs::metadata(path).map_err(|err| ScanFailure::new(path, &err.to_string()))?;
    if !meta.is_file() {
        return Err(ScanFailure::new(path, "expected a regular audio file"));
    }
    Ok(FoundFile {
        path: text.to_owned(),
        file_size: meta.len(),
        modified_at: meta.modified().ok().map_or(0, unix_millis),
    })
}

/// How far ahead of the clock a modification time can be before it stops
/// counting as "being written right now".
const MAX_FUTURE_SKEW_MS: i64 = 3_600_000;

/// Whether `file` was modified within `min_age` of `now` (Unix milliseconds).
fn is_unsettled(file: &FoundFile, now: i64, min_age: Duration) -> bool {
    if min_age.is_zero() {
        return false;
    }
    let min_age_ms = i64::try_from(min_age.as_millis()).unwrap_or(i64::MAX);
    file.modified_at > now.saturating_sub(min_age_ms)
        && file.modified_at <= now.saturating_add(MAX_FUTURE_SKEW_MS)
}

/// Imports arbitrary audio files and/or folders dropped into the app.
///
/// Folders are added as library roots and walked recursively; individual audio
/// files are indexed in place without moving or copying them and without
/// adding their parent folder as a root.
pub fn import_paths(library: &mut Library, paths: &[PathBuf]) -> Result<ScanReport, CoreError> {
    let started = Instant::now();
    let mut report = ScanReport::default();
    let mut found: Vec<FoundFile> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let excluded = library.set_folders()?;
    for path in paths {
        let Ok(canonical) = std::fs::canonicalize(path) else {
            report
                .failed
                .push(ScanFailure::new(path, "file or folder could not be found"));
            continue;
        };
        if excluded.iter().any(|folder| canonical.starts_with(folder)) {
            continue;
        }
        if canonical.is_dir() {
            let _ = add_root(library, &canonical);
            let mut noop = |_: usize| {};
            if let Some(mut walk) =
                walk::walk_root_with_folders(&canonical, &excluded, &mut noop, &mut |_| {})
            {
                report.failed.append(&mut walk.failures);
                for file in walk.files {
                    if seen.insert(file.path.clone()) {
                        found.push(file);
                    }
                }
            }
        } else if canonical.is_file() {
            if !audio_path(&canonical) {
                continue;
            }
            match inspect_canonical_audio(&canonical) {
                Ok(file) if seen.insert(file.path.clone()) => found.push(file),
                Ok(_) => {}
                Err(failure) => report.failed.push(failure),
            }
        }
    }

    // FLACs from conversions waiting for relocation aren't tracks yet, as in a scan.
    let waiting = library.pending_conversion_outputs()?;
    found.retain(|file| !waiting.contains(&file.path));

    if !found.is_empty() {
        let refs: Vec<&FoundFile> = found.iter().collect();
        let noop = |_: ScanProgress| {};
        let options = ReadOptions {
            refresh: false,
            skip_unreadable: false,
            is_cancelled: &|| false,
        };
        read_and_save(library, &refs, &options, &noop, &mut report)?;
        report.import = crate::import_check::check_pending(library)?;
    }

    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

fn walk_all(
    roots: &[PathBuf],
    excluded: &[String],
    on_progress: &(dyn Fn(ScanProgress) + Sync),
    report: &mut ScanReport,
) -> Vec<RootWalk> {
    let mut walks = Vec::new();
    let mut found_before = 0;
    for root in roots {
        let mut on_found = |n: usize| {
            on_progress(ScanProgress::Walking {
                found: (found_before + n) as u64,
            });
        };
        match walk::walk_root_with_folders(root, excluded, &mut on_found, &mut |_| {}) {
            Some(mut walk) => {
                found_before += walk.files.len();
                report.failed.append(&mut walk.failures);
                walks.push(walk);
            }
            None => report
                .unavailable_roots
                .push(root.to_string_lossy().into_owned()),
        }
    }
    walks
}

/// Moves every root without a single audio file, but with tracks the library
/// last saw there, from `walks` to the unavailable ones.
fn drop_emptied_roots(
    library: &Library,
    walks: &mut Vec<RootWalk>,
    report: &mut ScanReport,
) -> Result<(), CoreError> {
    let mut kept = Vec::with_capacity(walks.len());
    for walk in walks.drain(..) {
        if walk.files.is_empty()
            && library
                .file_states_under(&walk.root)?
                .iter()
                .any(|state| state.missing_since.is_none())
        {
            report.unavailable_roots.push(walk.root);
        } else {
            kept.push(walk);
        }
    }
    *walks = kept;
    Ok(())
}

/// Stored records under every walked root, by path.
fn stored_states(
    library: &Library,
    walks: &[RootWalk],
) -> Result<HashMap<String, StoredFileState>, CoreError> {
    let mut stored = HashMap::new();
    for walk in walks {
        for state in library.file_states_under(&walk.root)? {
            stored.insert(state.path.clone(), state);
        }
    }
    Ok(stored)
}

/// Found files across all roots, once each even when roots nest.
fn unique_files(walks: &[RootWalk]) -> Vec<&FoundFile> {
    let mut seen = HashSet::new();
    walks
        .iter()
        .flat_map(|walk| &walk.files)
        .filter(|file| seen.insert(file.path.as_str()))
        .collect()
}

struct ReadOptions<'a> {
    refresh: bool,
    skip_unreadable: bool,
    is_cancelled: &'a (dyn Fn() -> bool + Sync),
}

fn read_and_save(
    library: &mut Library,
    files: &[&FoundFile],
    options: &ReadOptions<'_>,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
    report: &mut ScanReport,
) -> Result<(), CoreError> {
    let total = files.len() as u64;
    let read = AtomicU64::new(0);
    let mut saved = 0;
    for batch in files.chunks(SAVE_BATCH) {
        if (options.is_cancelled)() {
            break;
        }
        let results: Vec<(Option<ScannedTrack>, Option<ScanFailure>)> = batch
            .par_iter()
            .filter_map(|file| {
                if (options.is_cancelled)() {
                    return None;
                }
                let (track, failure) = read_file(file);
                // Checked after a failure, so a disk that went away while the
                // file was being read counts too.
                let skip = options.skip_unreadable
                    && failure.is_some()
                    && !is_readable(Path::new(&file.path));
                let done = read.fetch_add(1, Ordering::Relaxed) + 1;
                on_progress(ScanProgress::Processing { done, total });
                Some(((!skip).then_some(track), failure))
            })
            .collect();
        let (tracks, failures): (Vec<_>, Vec<_>) = results.into_iter().unzip();
        let tracks: Vec<ScannedTrack> = tracks.into_iter().flatten().collect();
        report.failed.extend(failures.into_iter().flatten());
        for (_, outcome) in library.upsert_read_batch(
            &tracks,
            options.refresh,
            overtone_audio::tags::READER_VERSION,
        )? {
            match outcome {
                UpsertOutcome::Inserted => report.added += 1,
                UpsertOutcome::Updated => report.updated += 1,
                UpsertOutcome::Unchanged => report.unchanged += 1,
            }
        }
        saved += tracks.len() as u64;
        on_progress(ScanProgress::Saving { done: saved, total });
    }
    Ok(())
}

/// Whether the file can be opened and read from, whatever is in it.
pub(crate) fn is_readable(path: &Path) -> bool {
    use std::io::Read;
    std::fs::File::open(path).is_ok_and(|mut file| file.read(&mut [0; 1]).is_ok())
}

/// Reads tags and hashes the audio of one file. Problems are reported, not
/// fatal: the track is stored with whatever could be read, so it shows up in
/// the library and can be reviewed.
pub(crate) fn read_file(file: &FoundFile) -> (ScannedTrack, Option<ScanFailure>) {
    let path = Path::new(&file.path);
    let mut problems = Vec::new();
    let FileMetadata {
        mut properties,
        tags,
        embedded,
    } = match read_metadata(path) {
        Ok(metadata) => metadata,
        // Tag reading lands in a separate work package; until then, a
        // stub is not a problem with the file.
        Err(AudioError::NotImplemented(_)) => FileMetadata::default(),
        Err(err) => {
            problems.push(format!("tags: {err}"));
            FileMetadata::default()
        }
    };
    let (audio_hash, container_format) = match hash_payload(path) {
        Ok(payload) => (Some(payload.hash), payload.format),
        Err(err) => {
            problems.push(format!("audio hash: {err}"));
            (None, None)
        }
    };
    properties.format = properties.format.or(container_format).or_else(|| {
        path.extension()
            .and_then(|ext| ext.to_str())
            .and_then(AudioFormat::from_extension)
    });
    let failure = (!problems.is_empty()).then(|| ScanFailure {
        path: file.path.clone(),
        reason: problems.join("; "),
    });
    let track = ScannedTrack {
        path: file.path.clone(),
        file_size: file.file_size,
        modified_at: file.modified_at,
        audio_hash,
        properties,
        tags,
        embedded,
    };
    (track, failure)
}

/// Flags tracks under each walked root whose file wasn't found, keeping the
/// original timestamp for tracks already missing. Paths the walk couldn't
/// read are left alone: their files may well still be there.
fn mark_missing(
    library: &mut Library,
    walks: &[RootWalk],
    found: &[&FoundFile],
    stored: &HashMap<String, StoredFileState>,
    report: &mut ScanReport,
) -> Result<(), CoreError> {
    let found: HashSet<&str> = found.iter().map(|file| file.path.as_str()).collect();
    let unreadable: Vec<&str> = walks
        .iter()
        .flat_map(|walk| walk.unreadable.iter().map(String::as_str))
        .collect();
    let mut missing: Vec<&StoredFileState> = stored
        .values()
        .filter(|state| !found.contains(state.path.as_str()))
        .filter(|state| {
            !unreadable
                .iter()
                .any(|dir| is_at_or_under(&state.path, dir))
        })
        .collect();
    missing.sort_by_key(|state| state.id);
    report.missing = missing.len() as u64;
    let newly_missing: Vec<TrackId> = missing
        .iter()
        .filter(|state| state.missing_since.is_none())
        .map(|state| state.id)
        .collect();
    library.set_missing(&newly_missing, Some(unix_millis(SystemTime::now())))?;
    Ok(())
}
