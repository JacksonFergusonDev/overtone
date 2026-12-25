//! Bringing Serato's play history into the library, read-only.
//!
//! `master.sqlite` is copied and only the copy is opened, because SQLite can
//! create files beside any database it opens. That works while Serato is
//! running: see [`copy_database`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use overtone_library::{HistorySource, Library, NewEntry, NewSession, same_session};
use overtone_model::UnixMillis;
use overtone_sync_serato::SERATO_DIR_NAME;
use overtone_sync_serato::history::{
    HISTORY_DIR, HistoryEntry, HistorySession, has_history, history_is_intact,
    read_history_database, read_session_files,
};
use overtone_sync_serato::library::MASTER_SQLITE_RELATIVE;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;
use crate::rekordbox_db::working_copy;

pub(super) const SERATO: &str = "serato";

/// Raise it when a reader starts giving different values for the same files,
/// so unchanged files are read again.
const READER_VERSION: u32 = 1;

/// How often to try for a copy that wasn't being written.
const COPY_ATTEMPTS: u32 = 3;
const RETRY_AFTER: Duration = Duration::from_millis(250);

/// Where to look for play history.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HistorySources {
    /// Serato DJ 4's `master.sqlite`.
    pub serato_master: Option<PathBuf>,
    /// `_Serato_` folders, whose `History` Serato DJ 3 and earlier wrote.
    pub serato_dirs: Vec<PathBuf>,
}

impl HistorySources {
    /// Serato DJ 4's library, `~/Music/_Serato_`, and `_Serato_` on each
    /// mounted drive.
    pub fn default_locations() -> Result<Self, CoreError> {
        let home = overtone_fs::paths::home_dir().ok_or(CoreError::NoDataDir)?;
        let mut serato_dirs = vec![home.join("Music").join(SERATO_DIR_NAME)];
        if let Ok(volumes) = std::fs::read_dir("/Volumes") {
            let mut found: Vec<PathBuf> = volumes
                .filter_map(Result::ok)
                .map(|volume| volume.path().join(SERATO_DIR_NAME))
                .filter(|dir| dir.join(HISTORY_DIR).is_dir())
                .collect();
            found.sort();
            serato_dirs.extend(found);
        }
        Ok(Self {
            serato_master: Some(home.join(MASTER_SQLITE_RELATIVE)),
            serato_dirs,
        })
    }

    fn places(&self) -> Vec<Place> {
        self.serato_master
            .iter()
            .cloned()
            .map(Place::Database)
            .chain(self.serato_dirs.iter().cloned().map(Place::Folder))
            .collect()
    }
}

/// What happened with one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HistoryImportStatus {
    Imported,
    /// Nothing there changed since the last import.
    Unchanged,
    /// No play history there.
    NotFound,
    /// It couldn't be read. What was imported before is kept.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistoryImportSource {
    pub path: String,
    pub status: HistoryImportStatus,
    pub sessions: usize,
    /// Why it failed, or which files were damaged.
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistoryImportReport {
    pub sources: Vec<HistoryImportSource>,
    pub sessions_added: usize,
    pub entries_added: usize,
    pub entries_updated: usize,
}

impl HistoryImportReport {
    /// Whether the library's history is different afterwards.
    pub fn changed(&self) -> bool {
        self.sessions_added + self.entries_added + self.entries_updated > 0
    }
}

enum Place {
    Database(PathBuf),
    Folder(PathBuf),
}

/// Sessions, and what couldn't be read.
type Found = (Vec<NewSession>, Option<String>);

impl Place {
    fn path(&self) -> &Path {
        match self {
            Self::Database(path) | Self::Folder(path) => path,
        }
    }

    /// Sizes and modification times of the files read, or `None` when there
    /// are none.
    fn fingerprint(&self) -> Option<String> {
        match self {
            Self::Database(path) => {
                let file = stamp(path)?;
                let wal = stamp(&wal_of(path)).unwrap_or_default();
                Some(format!("{file};{wal}"))
            }
            Self::Folder(dir) => {
                let history = dir.join(HISTORY_DIR);
                let mut files: Vec<String> = std::fs::read_dir(history.join("Sessions"))
                    .ok()?
                    .filter_map(Result::ok)
                    .filter_map(|entry| {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        Some(format!("{name}:{}", stamp(&entry.path())?))
                    })
                    .collect();
                files.sort();
                files.extend(stamp(&history.join("history.database")));
                Some(format!("{};{:x}", files.len(), fnv(&files.join(";"))))
            }
        }
    }

    fn read(&self, now: UnixMillis) -> Result<Option<Found>, CoreError> {
        let now = now / 1000;
        let part = |path: &Path, reason: &str| {
            format!("Couldn't read all of {}: {reason}", path.display())
        };
        let (sessions, message) = match self {
            Self::Database(path) => {
                let (_dir, copy) = copy_database(path)?;
                if !has_history(&copy)? {
                    return Ok(None);
                }
                let (sessions, damage) = read_history_database(&copy, now)?;
                (sessions, damage.map(|reason| part(path, &reason)))
            }
            Self::Folder(dir) => {
                let files = read_session_files(dir, now)?;
                let message = match files.damaged.as_slice() {
                    [] => None,
                    [(path, reason)] => Some(part(path, reason)),
                    [(path, reason), rest @ ..] => {
                        Some(format!("{} (and {} more)", part(path, reason), rest.len()))
                    }
                };
                (files.sessions, message)
            }
        };
        let sessions = sessions.into_iter().filter_map(new_session).collect();
        Ok(Some((sessions, message)))
    }
}

fn wal_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}

fn stamp(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path)
        .ok()
        .filter(std::fs::Metadata::is_file)?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("{}@{}", meta.len(), modified.as_nanos()))
}

/// FNV-1a, which gives the same answer in every release.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Copies a database another program may be writing.
///
/// In WAL mode a writer appends to the `-wal`, and only a checkpoint writes
/// the main file. The main file is copied first, so a checkpoint is the one
/// thing that can tear the pair, and it changes the main file's modification
/// time. Transactions committed to the `-wal` meanwhile are either whole in
/// the copy or fail its checksums and are ignored; the next refresh gets
/// them. The integrity check covers a writer that isn't in WAL mode.
fn copy_database(live: &Path) -> Result<Copied, CoreError> {
    copy_unchanged(live, RETRY_AFTER, working_copy)
}

/// A temporary folder and the copy in it.
type Copied = (tempfile::TempDir, PathBuf);

fn copy_unchanged(
    live: &Path,
    retry_after: Duration,
    mut copy: impl FnMut(&Path) -> Result<Copied, CoreError>,
) -> Result<Copied, CoreError> {
    for attempt in 1..=COPY_ATTEMPTS {
        let before = stamp(live);
        let (dir, copy) = copy(live)?;
        if before == stamp(live) && history_is_intact_or_absent(&copy) {
            return Ok((dir, copy));
        }
        if attempt < COPY_ATTEMPTS {
            std::thread::sleep(retry_after);
        }
    }
    Err(CoreError::PlayHistory(format!(
        "{} kept changing while it was copied; try again in a moment",
        live.display()
    )))
}

fn history_is_intact_or_absent(copy: &Path) -> bool {
    match has_history(copy) {
        Ok(true) => history_is_intact(copy),
        Ok(false) => true,
        Err(_) => false,
    }
}

/// Imports play history from `sources`. Importing again changes nothing, and
/// history that has gone from Serato stays here.
pub fn import(
    library: &Library,
    sources: &HistorySources,
    now: UnixMillis,
) -> Result<HistoryImportReport, CoreError> {
    import_places(library, &sources.places(), now, false)
}

/// Imports again from the places the DJ has already imported from, if they
/// changed. Never reads a new place.
pub fn refresh(
    library: &Library,
    sources: &HistorySources,
    now: UnixMillis,
) -> Result<HistoryImportReport, CoreError> {
    let known = library.play_history_sources(SERATO)?;
    let places: Vec<Place> = sources
        .places()
        .into_iter()
        .filter(|place| {
            known
                .iter()
                .any(|k| k.path == place.path().to_string_lossy())
        })
        .collect();
    import_places(library, &places, now, true)
}

fn import_places(
    library: &Library,
    places: &[Place],
    now: UnixMillis,
    skip_unchanged: bool,
) -> Result<HistoryImportReport, CoreError> {
    let mut known: HashMap<String, HistorySource> = library
        .play_history_sources(SERATO)?
        .into_iter()
        .map(|source| (source.path.clone(), source))
        .collect();
    let fingerprints: Vec<Option<String>> = places.iter().map(Place::fingerprint).collect();
    let unchanged = |place: &Place, fingerprint: &str| {
        known
            .get(place.path().to_string_lossy().as_ref())
            .is_some_and(|k| k.fingerprint == fingerprint && k.reader_version == READER_VERSION)
    };
    // The places describe the same sessions, so they are read together or
    // not at all.
    let all_unchanged = places
        .iter()
        .zip(&fingerprints)
        .all(|(place, f)| f.as_deref().is_none_or(|f| unchanged(place, f)));

    let mut report = HistoryImportReport::default();
    let mut sessions: Vec<NewSession> = Vec::new();
    let mut read = Vec::new();
    for (place, fingerprint) in places.iter().zip(fingerprints) {
        let path = place.path().to_string_lossy().into_owned();
        let mut source = HistoryImportSource {
            path: path.clone(),
            status: HistoryImportStatus::NotFound,
            sessions: 0,
            message: None,
        };
        if let Some(fingerprint) = fingerprint {
            if skip_unchanged && all_unchanged {
                source.status = HistoryImportStatus::Unchanged;
                source.message = known.remove(&path).and_then(|k| k.problem);
            } else {
                match place.read(now) {
                    Ok(None) => {}
                    Ok(Some((found, message))) => {
                        source.status = HistoryImportStatus::Imported;
                        source.sessions = found.len();
                        source.message.clone_from(&message);
                        for session in found {
                            combine(&mut sessions, session);
                        }
                        read.push(HistorySource {
                            path,
                            fingerprint,
                            reader_version: READER_VERSION,
                            imported_at: now,
                            problem: message,
                        });
                    }
                    Err(err) => {
                        source.status = HistoryImportStatus::Failed;
                        source.message = Some(err.to_string());
                    }
                }
            }
        }
        report.sources.push(source);
    }
    if !read.is_empty() {
        sessions.sort_by_key(|session| session.started_at);
        let changes = library.import_play_history(SERATO, &read, now, &sessions)?;
        report.sessions_added = changes.sessions_added;
        report.entries_added = changes.entries_added;
        report.entries_updated = changes.entries_updated;
    }
    Ok(report)
}

/// Adds a session, or what it knows beyond the one already there. The
/// database is read first, so its values win.
fn combine(sessions: &mut Vec<NewSession>, session: NewSession) {
    let Some(kept) = sessions.iter_mut().find(|kept| {
        kept.started_at == session.started_at && same_session(&kept.entries, &session.entries)
    }) else {
        sessions.push(session);
        return;
    };
    kept.ended_at = kept.ended_at.max(session.ended_at);
    kept.utc_offset = kept.utc_offset.or(session.utc_offset);
    kept.device = kept.device.take().or(session.device);
    let place = |e: &NewEntry| (e.loaded_at, e.deck);
    let have: HashSet<_> = kept.entries.iter().map(place).collect();
    kept.entries.extend(
        session
            .entries
            .into_iter()
            .filter(|e| !have.contains(&place(e))),
    );
    kept.entries.sort_by_key(|entry| entry.loaded_at);
}

fn millis(seconds: i64) -> Option<UnixMillis> {
    seconds.checked_mul(1000)
}

fn new_session(session: HistorySession) -> Option<NewSession> {
    Some(NewSession {
        source_key: session.started_at.to_string(),
        started_at: millis(session.started_at)?,
        ended_at: session.ended_at.and_then(millis),
        utc_offset: session.utc_offset,
        device: session.device,
        entries: session.entries.into_iter().filter_map(new_entry).collect(),
    })
}

fn new_entry(entry: HistoryEntry) -> Option<NewEntry> {
    Some(NewEntry {
        loaded_at: millis(entry.loaded_at)?,
        released_at: entry.released_at.and_then(millis),
        deck: entry.deck.unwrap_or(0),
        marked_played: Some(entry.marked_played),
        path: entry.path,
        file_name: entry.file_name,
        stream_uri: entry.stream_uri,
        title: entry.title,
        artist: entry.artist,
        album: entry.album,
        genre: entry.genre,
        bpm: entry.bpm,
        key: entry.key,
        file_size: entry.file_size,
        duration_ms: entry.duration_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_that_changed_while_it_was_copied_is_copied_again() {
        let dir = tempfile::TempDir::new().expect("dir");
        let live = dir.path().join("master.sqlite");
        overtone_sync_serato::history::fixture::Connection::open(&live)
            .expect("open")
            .execute_batch("CREATE TABLE asset (id INTEGER)")
            .expect("table");
        // A checkpoint during the first `changes` copies. The copies
        // themselves are whole, so only the live file can tell.
        let attempt = |changes: usize| {
            let mut copies = 0;
            let done = copy_unchanged(&live, Duration::ZERO, |path| {
                let copied = working_copy(path)?;
                copies += 1;
                if copies <= changes {
                    let grown = std::fs::OpenOptions::new()
                        .append(true)
                        .open(path)
                        .expect("open");
                    let size = grown.metadata().expect("size").len();
                    grown.set_len(size + 4096).expect("grow");
                }
                Ok(copied)
            });
            (copies, done.is_ok())
        };
        assert_eq!(attempt(0), (1, true));
        assert_eq!(attempt(1), (2, true));
        assert_eq!(attempt(usize::MAX), (3, false));
    }
}
