//! Play history imported from DJ apps: stored as recorded, never deleted.

use std::collections::HashMap;

use overtone_model::{DjApp, TrackId, UnixMillis};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{Library, LibraryError, now_millis};

/// The DJ's own word for a set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SetLabel {
    Gig,
    Practice,
    /// Left out of every statistic, but kept in the log.
    Ignored,
}

impl SetLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gig => "gig",
            Self::Practice => "practice",
            Self::Ignored => "ignored",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Gig, Self::Practice, Self::Ignored]
            .into_iter()
            .find(|label| label.as_str() == value)
    }
}

/// A place history was imported from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistorySource {
    pub path: String,
    pub fingerprint: String,
    pub reader_version: u32,
    pub imported_at: UnixMillis,
    /// What couldn't be read there.
    pub problem: Option<String>,
}

/// One session to import. Times are Unix milliseconds, UTC.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NewSession {
    pub source_key: String,
    pub started_at: UnixMillis,
    pub ended_at: Option<UnixMillis>,
    pub utc_offset: Option<i32>,
    pub device: Option<String>,
    pub entries: Vec<NewEntry>,
}

/// One track loaded onto a deck, as the DJ app recorded it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NewEntry {
    pub loaded_at: UnixMillis,
    pub released_at: Option<UnixMillis>,
    /// 0 when the app doesn't record decks.
    pub deck: i64,
    pub marked_played: Option<bool>,
    pub path: Option<String>,
    pub file_name: Option<String>,
    pub stream_uri: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub file_size: Option<i64>,
    pub duration_ms: Option<i64>,
}

impl NewEntry {
    /// Identify repeated loads using the recorded file and version evidence.
    /// Bare and streamed loads have no file identity to share.
    fn decision_key(&self) -> Option<String> {
        let path = self.path.as_deref().filter(|path| !path.is_empty())?;
        if self.stream_uri.is_some() {
            return None;
        }
        Some(
            serde_json::json!([
                path,
                self.artist,
                self.title,
                self.file_size.filter(|size| *size > 0),
                self.duration_ms.filter(|duration| *duration > 0),
            ])
            .to_string(),
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredSession {
    pub id: i64,
    pub started_at: UnixMillis,
    pub ended_at: Option<UnixMillis>,
    pub utc_offset: Option<i32>,
    pub device: Option<String>,
    pub last_seen_at: UnixMillis,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredEntry {
    pub id: i64,
    pub session_id: i64,
    pub entry: NewEntry,
    decision_source: Option<String>,
}

impl StoredEntry {
    pub fn decision_key(&self) -> String {
        self.decision_source
            .clone()
            .or_else(|| self.entry.decision_key())
            .unwrap_or_else(|| self.id.to_string())
    }
}

/// Explicit associations (true) and rejections (false) by source and track.
pub type HistoryDecisions = HashMap<String, HashMap<TrackId, bool>>;

/// What an import changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistoryChanges {
    pub sessions_added: usize,
    pub entries_added: usize,
    pub entries_updated: usize,
}

const ENTRY_COLUMNS: &str = "loaded_at, released_at, deck, marked_played, path, file_name, \
                             stream_uri, title, artist, album, genre, bpm, musical_key, \
                             file_size, duration_ms";

fn entry_from(row: &Row<'_>, at: usize) -> rusqlite::Result<NewEntry> {
    Ok(NewEntry {
        loaded_at: row.get(at)?,
        released_at: row.get(at + 1)?,
        deck: row.get(at + 2)?,
        marked_played: row.get(at + 3)?,
        path: row.get(at + 4)?,
        file_name: row.get(at + 5)?,
        stream_uri: row.get(at + 6)?,
        title: row.get(at + 7)?,
        artist: row.get(at + 8)?,
        album: row.get(at + 9)?,
        genre: row.get(at + 10)?,
        bpm: row.get(at + 11)?,
        key: row.get(at + 12)?,
        file_size: row.get(at + 13)?,
        duration_ms: row.get(at + 14)?,
    })
}

/// Borrowed repository view for play-history sessions, entries, labels, and
/// track-matching decisions.
#[derive(Clone, Copy)]
pub struct PlayHistoryRepo<'a> {
    library: &'a Library,
}

impl<'a> PlayHistoryRepo<'a> {
    pub(crate) fn new(library: &'a Library) -> Self {
        Self { library }
    }

    /// Explicit decisions, indexed by the imported source identity and library track.
    pub fn play_history_decisions(&self) -> Result<HistoryDecisions, LibraryError> {
        let mut stmt = self
            .library
            .conn
            .prepare("SELECT source, track_id, accepted FROM play_history_decisions")?;
        let mut decisions = HistoryDecisions::new();
        for row in stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, TrackId(row.get(1)?), row.get(2)?))
        })? {
            let (source, track, accepted) = row?;
            decisions.entry(source).or_default().insert(track, accepted);
        }
        Ok(decisions)
    }

    /// Accepts, rejects or forgets a decision for one source and library track.
    pub fn set_play_history_decision(
        &self,
        source: &str,
        entries: &[i64],
        track: TrackId,
        accepted: Option<bool>,
    ) -> Result<(), LibraryError> {
        self.library.transaction(|library| {
            if accepted == Some(true) {
                library.conn.execute(
                    "DELETE FROM play_history_decisions WHERE source = ?1 AND accepted = 1",
                    [source],
                )?;
            }
            if let Some(accepted) = accepted {
                library.conn.execute(
                    "INSERT OR REPLACE INTO play_history_decisions (source, track_id, accepted) \
                     VALUES (?1, ?2, ?3) \
                     ON CONFLICT (source, track_id) DO UPDATE SET accepted = excluded.accepted",
                    params![source, track.0, accepted],
                )?;
                let mut pin = library.conn.prepare_cached(
                    "UPDATE play_history_entries SET decision_source = ?1 WHERE id = ?2",
                )?;
                for entry in entries {
                    pin.execute(params![source, entry])?;
                }
            } else {
                library.conn.execute(
                    "DELETE FROM play_history_decisions WHERE source = ?1 AND track_id = ?2",
                    params![source, track.0],
                )?;
            }
            Ok(())
        })
    }

    /// Adds what `sessions` holds that isn't stored yet and updates entries
    /// that changed, such as one that was still on a deck last time. An empty
    /// value never replaces a stored one, so a poorer source can follow a
    /// richer one.
    pub fn import_play_history(
        &self,
        app: DjApp,
        sources: &[HistorySource],
        imported_at: UnixMillis,
        sessions: &[NewSession],
    ) -> Result<HistoryChanges, LibraryError> {
        self.library.transaction(|library| {
            let mut changes = HistoryChanges::default();
            for session in sessions {
                library.import_session(app, imported_at, session, &mut changes)?;
            }
            for source in sources {
                library.conn.execute(
                    "INSERT OR REPLACE INTO play_history_sources \
                     (app, path, fingerprint, reader_version, imported_at, problem) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        app.as_str(),
                        source.path,
                        source.fingerprint,
                        source.reader_version,
                        source.imported_at,
                        source.problem
                    ],
                )?;
            }
            Ok(changes)
        })
    }

    pub fn play_history_sources(&self, app: DjApp) -> Result<Vec<HistorySource>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT path, fingerprint, reader_version, imported_at, problem \
             FROM play_history_sources \
             WHERE app = ?1 ORDER BY path",
        )?;
        let rows = stmt.query_map([app.as_str()], |row| {
            Ok(HistorySource {
                path: row.get(0)?,
                fingerprint: row.get(1)?,
                reader_version: row.get(2)?,
                imported_at: row.get(3)?,
                problem: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every session, oldest first.
    pub fn play_history_sessions(&self) -> Result<Vec<StoredSession>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT id, started_at, ended_at, utc_offset, device, last_seen_at \
             FROM play_history_sessions ORDER BY started_at, id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(StoredSession {
                id: row.get(0)?,
                started_at: row.get(1)?,
                ended_at: row.get(2)?,
                utc_offset: row.get(3)?,
                device: row.get(4)?,
                last_seen_at: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every entry, in the order they were loaded.
    pub fn play_history_entries(&self) -> Result<Vec<StoredEntry>, LibraryError> {
        let mut stmt = self.library.conn.prepare(&format!(
            "SELECT id, session_id, decision_source, {ENTRY_COLUMNS} FROM play_history_entries \
             ORDER BY loaded_at, session_id, id"
        ))?;
        let rows = stmt.query_map([], |row| {
            Ok(StoredEntry {
                id: row.get(0)?,
                session_id: row.get(1)?,
                decision_source: row.get(2)?,
                entry: entry_from(row, 3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn play_history_labels(&self) -> Result<HashMap<i64, SetLabel>, LibraryError> {
        let mut stmt = self
            .library
            .conn
            .prepare("SELECT entry_id, label FROM play_history_labels")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?;
        rows.map(|row| {
            let (entry, label) = row?;
            let parsed = SetLabel::parse(&label).ok_or(LibraryError::Corrupt {
                column: "label",
                value: label,
            })?;
            Ok((entry, parsed))
        })
        .collect()
    }

    /// Labels `entries`, or clears their labels.
    pub fn label_play_history_entries(
        &self,
        entries: &[i64],
        label: Option<SetLabel>,
    ) -> Result<(), LibraryError> {
        self.library.transaction(|library| {
            let now = now_millis();
            for entry in entries {
                match label {
                    Some(label) => library
                        .conn
                        .prepare_cached(
                            "INSERT OR REPLACE INTO play_history_labels \
                             (entry_id, label, labeled_at) VALUES (?1, ?2, ?3)",
                        )?
                        .execute(params![entry, label.as_str(), now])?,
                    None => library
                        .conn
                        .prepare_cached("DELETE FROM play_history_labels WHERE entry_id = ?1")?
                        .execute([entry])?,
                };
            }
            Ok(())
        })
    }
}

impl Library {
    /// Returns a borrowed repository view for play-history persistence.
    pub fn play_history(&self) -> PlayHistoryRepo<'_> {
        PlayHistoryRepo::new(self)
    }

    /// Explicit decisions, indexed by the imported source identity and library track.
    pub fn play_history_decisions(&self) -> Result<HistoryDecisions, LibraryError> {
        self.play_history().play_history_decisions()
    }

    /// Accepts, rejects or forgets a decision for one source and library track.
    pub fn set_play_history_decision(
        &self,
        source: &str,
        entries: &[i64],
        track: TrackId,
        accepted: Option<bool>,
    ) -> Result<(), LibraryError> {
        self.play_history()
            .set_play_history_decision(source, entries, track, accepted)
    }

    /// Adds what `sessions` holds that isn't stored yet and updates entries
    /// that changed, such as one that was still on a deck last time. An empty
    /// value never replaces a stored one, so a poorer source can follow a
    /// richer one.
    pub fn import_play_history(
        &self,
        app: DjApp,
        sources: &[HistorySource],
        imported_at: UnixMillis,
        sessions: &[NewSession],
    ) -> Result<HistoryChanges, LibraryError> {
        self.play_history()
            .import_play_history(app, sources, imported_at, sessions)
    }

    fn import_session(
        &self,
        app: DjApp,
        now: UnixMillis,
        session: &NewSession,
        changes: &mut HistoryChanges,
    ) -> Result<(), LibraryError> {
        let id = if let Some(id) = self.stored_session(app, session)? {
            self.conn
                .prepare_cached(
                    "UPDATE play_history_sessions SET \
                     ended_at = MAX(COALESCE(ended_at, ?2), COALESCE(?2, ended_at)), \
                     utc_offset = COALESCE(utc_offset, ?3), device = COALESCE(device, ?4), \
                     last_seen_at = MAX(last_seen_at, ?5) WHERE id = ?1",
                )?
                .execute(params![
                    id,
                    session.ended_at,
                    session.utc_offset,
                    session.device,
                    now
                ])?;
            id
        } else {
            changes.sessions_added += 1;
            self.conn.execute(
                "INSERT INTO play_history_sessions \
                 (app, source_key, started_at, ended_at, utc_offset, device, last_seen_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    app.as_str(),
                    self.free_key(app, &session.source_key)?,
                    session.started_at,
                    session.ended_at,
                    session.utc_offset,
                    session.device,
                    now
                ],
            )?;
            self.conn.last_insert_rowid()
        };

        let stored: HashMap<(i64, i64, i64), (i64, NewEntry)> = self
            .conn
            .prepare_cached(&format!(
                "SELECT id, occurrence, {ENTRY_COLUMNS} FROM play_history_entries \
                 WHERE session_id = ?1"
            ))?
            .query_map([id], |row| {
                let entry = entry_from(row, 2)?;
                Ok((
                    (entry.loaded_at, entry.deck, row.get(1)?),
                    (row.get(0)?, entry),
                ))
            })?
            .collect::<Result<_, _>>()?;
        let mut seen: HashMap<(i64, i64), i64> = HashMap::new();
        for entry in &session.entries {
            let next = seen.entry((entry.loaded_at, entry.deck)).or_default();
            let occurrence = *next;
            *next += 1;
            match stored.get(&(entry.loaded_at, entry.deck, occurrence)) {
                None => {
                    let source = self.reviewed_source(entry)?;
                    self.write_entry(None, id, occurrence, entry, source.as_deref())?;
                    changes.entries_added += 1;
                }
                Some((entry_id, old)) => {
                    let merged = merge(old, entry);
                    if merged != *old {
                        // Keep decisions inherited before a refresh corrected tags or added size or duration.
                        let source = match self.reviewed_source(old)? {
                            Some(source) => Some(source),
                            None => self.reviewed_source(&merged)?,
                        };
                        self.write_entry(
                            Some(*entry_id),
                            id,
                            occurrence,
                            &merged,
                            source.as_deref(),
                        )?;
                        changes.entries_updated += 1;
                    }
                }
            }
        }
        Ok(())
    }

    /// `key`, or with a number after it when another session has it.
    fn free_key(&self, app: DjApp, key: &str) -> Result<String, LibraryError> {
        let mut free = key.to_owned();
        let mut next = 2;
        while self
            .conn
            .prepare_cached(
                "SELECT 1 FROM play_history_sessions WHERE app = ?1 AND source_key = ?2",
            )?
            .exists(params![app.as_str(), free])?
        {
            free = format!("{key}#{next}");
            next += 1;
        }
        Ok(free)
    }

    /// The stored session this is: one that began in the same second and has
    /// a load in common, or failing that one whose deck was loaded with the
    /// same track at the same moment. Two computers can start in the same
    /// second, so the start alone isn't enough. Serato's list of sessions can
    /// be missing or a second off, and then the start differs.
    fn stored_session(
        &self,
        app: DjApp,
        session: &NewSession,
    ) -> Result<Option<i64>, LibraryError> {
        let began_then: Vec<i64> = self
            .conn
            .prepare_cached(
                "SELECT id FROM play_history_sessions \
                 WHERE app = ?1 AND (source_key = ?2 OR source_key LIKE ?2 || '#%') ORDER BY id",
            )?
            .query_map(params![app.as_str(), session.source_key], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        for id in began_then {
            let stored: Vec<NewEntry> = self
                .conn
                .prepare_cached(&format!(
                    "SELECT {ENTRY_COLUMNS} FROM play_history_entries WHERE session_id = ?1"
                ))?
                .query_map([id], |row| entry_from(row, 0))?
                .collect::<Result<_, _>>()?;
            if same_session(&stored, &session.entries) {
                return Ok(Some(id));
            }
        }
        let Some(first) = session.entries.first() else {
            return Ok(None);
        };
        Ok(self
            .conn
            .prepare_cached(
                "SELECT s.id FROM play_history_sessions AS s \
                 JOIN play_history_entries AS e ON e.session_id = s.id \
                 WHERE s.app = ?1 AND s.started_at BETWEEN ?2 - 60000 AND ?2 + 60000 \
                 AND e.loaded_at = ?2 AND e.deck = ?3 AND e.title IS ?4",
            )?
            .query_row(
                params![app.as_str(), first.loaded_at, first.deck, first.title],
                |row| row.get(0),
            )
            .optional()?)
    }

    fn reviewed_source(&self, entry: &NewEntry) -> Result<Option<String>, LibraryError> {
        let Some(key) = entry.decision_key() else {
            return Ok(None);
        };
        let found = self
            .conn
            .prepare_cached("SELECT 1 FROM play_history_decisions WHERE source = ?1 LIMIT 1")?
            .exists([&key])?;
        Ok(found.then_some(key))
    }

    fn write_entry(
        &self,
        id: Option<i64>,
        session: i64,
        occurrence: i64,
        entry: &NewEntry,
        decision_source: Option<&str>,
    ) -> Result<(), LibraryError> {
        // An upsert rather than REPLACE, which would delete the row and with
        // it the set's label.
        self.conn
            .prepare_cached(&format!(
                "INSERT INTO play_history_entries (id, session_id, occurrence, {ENTRY_COLUMNS}, decision_source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, \
                 ?17, ?18, ?19) ON CONFLICT (id) DO UPDATE SET released_at = excluded.released_at, \
                 decision_source = COALESCE(play_history_entries.decision_source, excluded.decision_source), \
                 marked_played = excluded.marked_played, path = excluded.path, \
                 file_name = excluded.file_name, stream_uri = excluded.stream_uri, \
                 title = excluded.title, artist = excluded.artist, album = excluded.album, \
                 genre = excluded.genre, bpm = excluded.bpm, musical_key = excluded.musical_key, \
                 file_size = excluded.file_size, duration_ms = excluded.duration_ms"
            ))?
            .execute(params![
                id,
                session,
                occurrence,
                entry.loaded_at,
                entry.released_at,
                entry.deck,
                entry.marked_played,
                entry.path,
                entry.file_name,
                entry.stream_uri,
                entry.title,
                entry.artist,
                entry.album,
                entry.genre,
                entry.bpm,
                entry.key,
                entry.file_size,
                entry.duration_ms,
                decision_source,
            ])?;
        Ok(())
    }

    pub fn play_history_sources(&self, app: DjApp) -> Result<Vec<HistorySource>, LibraryError> {
        self.play_history().play_history_sources(app)
    }

    /// Every session, oldest first.
    pub fn play_history_sessions(&self) -> Result<Vec<StoredSession>, LibraryError> {
        self.play_history().play_history_sessions()
    }

    /// Every entry, in the order they were loaded.
    pub fn play_history_entries(&self) -> Result<Vec<StoredEntry>, LibraryError> {
        self.play_history().play_history_entries()
    }

    pub fn play_history_labels(&self) -> Result<HashMap<i64, SetLabel>, LibraryError> {
        self.play_history().play_history_labels()
    }

    /// Labels `entries`, or clears their labels.
    pub fn label_play_history_entries(
        &self,
        entries: &[i64],
        label: Option<SetLabel>,
    ) -> Result<(), LibraryError> {
        self.play_history()
            .label_play_history_entries(entries, label)
    }
}

/// Whether two lists of loads that began in the same second are one session:
/// some deck was loaded at the same moment with the same track in both.
pub fn same_session(a: &[NewEntry], b: &[NewEntry]) -> bool {
    fn same<T: PartialEq>(a: Option<&T>, b: Option<&T>) -> bool {
        a.is_some() && a == b
    }
    let track = |a: &NewEntry, b: &NewEntry| {
        let bare = |e: &NewEntry| e.title.is_none() && e.path.is_none() && e.stream_uri.is_none();
        same(a.title.as_ref(), b.title.as_ref())
            || same(a.path.as_ref(), b.path.as_ref())
            || same(a.stream_uri.as_ref(), b.stream_uri.as_ref())
            || bare(a)
            || bare(b)
    };
    a.is_empty()
        || b.is_empty()
        || a.iter().any(|a| {
            b.iter()
                .any(|b| (a.loaded_at, a.deck) == (b.loaded_at, b.deck) && track(a, b))
        })
}

/// `new` over `old`, keeping what only `old` knows.
fn merge(old: &NewEntry, new: &NewEntry) -> NewEntry {
    fn pick<T: Clone>(new: Option<&T>, old: Option<&T>) -> Option<T> {
        new.or(old).cloned()
    }
    NewEntry {
        loaded_at: old.loaded_at,
        released_at: old.released_at.max(new.released_at),
        deck: old.deck,
        marked_played: old.marked_played.max(new.marked_played),
        path: pick(new.path.as_ref(), old.path.as_ref()),
        file_name: pick(new.file_name.as_ref(), old.file_name.as_ref()),
        stream_uri: pick(new.stream_uri.as_ref(), old.stream_uri.as_ref()),
        title: pick(new.title.as_ref(), old.title.as_ref()),
        artist: pick(new.artist.as_ref(), old.artist.as_ref()),
        album: pick(new.album.as_ref(), old.album.as_ref()),
        genre: pick(new.genre.as_ref(), old.genre.as_ref()),
        bpm: new.bpm.or(old.bpm),
        key: pick(new.key.as_ref(), old.key.as_ref()),
        file_size: new.file_size.or(old.file_size),
        duration_ms: new.duration_ms.or(old.duration_ms),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(at: i64) -> HistorySource {
        HistorySource {
            path: "/s".into(),
            fingerprint: at.to_string(),
            reader_version: 1,
            imported_at: at,
            problem: Some(format!("part {at}")),
        }
    }

    fn entry(at: i64, title: &str) -> NewEntry {
        NewEntry {
            loaded_at: at * 1000,
            released_at: Some((at + 100) * 1000),
            deck: 1,
            marked_played: Some(true),
            title: Some(title.into()),
            ..NewEntry::default()
        }
    }

    fn session(entries: Vec<NewEntry>) -> NewSession {
        NewSession {
            source_key: "1000".into(),
            started_at: 1_000_000,
            entries,
            ..NewSession::default()
        }
    }

    #[test]
    fn importing_again_changes_nothing_and_a_grown_session_is_added_to() {
        let lib = Library::open_in_memory().expect("open");
        let mut open = entry(1200, "b");
        open.released_at = None;
        open.marked_played = Some(false);
        let first = session(vec![entry(1000, "a"), open]);
        let import = |at, s: &NewSession| {
            lib.import_play_history(DjApp::Serato, &[source(at)], at, std::slice::from_ref(s))
                .expect("import")
        };
        assert_eq!(import(1, &first).entries_added, 2);
        let ids = |lib: &Library| -> Vec<i64> {
            lib.play_history_entries()
                .expect("entries")
                .iter()
                .map(|e| e.id)
                .collect()
        };
        let before = ids(&lib);
        lib.label_play_history_entries(&before, Some(SetLabel::Gig))
            .expect("label");
        assert_eq!(import(2, &first), HistoryChanges::default());

        let grown = session(vec![
            entry(1000, "a renamed"),
            entry(1200, "b"),
            entry(1300, "c"),
        ]);
        assert_eq!(
            import(3, &grown),
            HistoryChanges {
                sessions_added: 0,
                entries_added: 1,
                entries_updated: 2
            }
        );
        assert_eq!(ids(&lib)[..2], before, "ids and labels survive an update");
        assert_eq!(
            lib.play_history_labels().expect("labels")[&before[0]],
            SetLabel::Gig
        );

        // Serato's history was cleared, or a poorer source is read.
        import(4, &session(vec![]));
        assert_eq!(ids(&lib).len(), 3);
        let mut bare = entry(1000, "x");
        bare.title = None;
        bare.released_at = None;
        bare.marked_played = Some(false);
        assert_eq!(import(5, &session(vec![bare])).entries_updated, 0);
        assert_eq!(
            lib.play_history_sources(DjApp::Serato).expect("s"),
            [source(5)]
        );
    }

    #[test]
    fn two_loads_in_one_second_stay_apart_and_a_missing_key_still_matches() {
        let lib = Library::open_in_memory().expect("open");
        let twice = session(vec![entry(1000, "a"), entry(1000, "b")]);
        let import = |s: &NewSession| {
            lib.import_play_history(DjApp::Serato, &[source(1)], 1, std::slice::from_ref(s))
                .expect("import")
        };
        assert_eq!(import(&twice).entries_added, 2);
        let mut unnamed = twice.clone();
        unnamed.source_key = "1001".into();
        unnamed.utc_offset = Some(3600);
        unnamed.device = Some("Controller".into());
        assert_eq!(import(&unnamed), HistoryChanges::default());
        let sessions = lib.play_history_sessions().expect("sessions");
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].utc_offset, Some(3600));
        assert_eq!(sessions[0].device.as_deref(), Some("Controller"));
        // The same moment in another app is another session.
        lib.import_play_history(DjApp::Traktor, &[source(1)], 1, &[twice])
            .expect("import");
        assert_eq!(lib.play_history_sessions().expect("sessions").len(), 2);
    }

    #[test]
    fn two_computers_that_start_in_the_same_second_stay_apart() {
        let lib = Library::open_in_memory().expect("open");
        let import = |s: &NewSession| {
            lib.import_play_history(DjApp::Serato, &[source(1)], 1, std::slice::from_ref(s))
                .expect("import")
        };
        let mine = session(vec![entry(1000, "a"), entry(1200, "b")]);
        let theirs = session(vec![entry(1000, "x"), entry(1200, "y"), entry(1400, "z")]);
        assert_eq!(import(&mine).entries_added, 2);
        let added = import(&theirs);
        assert_eq!((added.sessions_added, added.entries_added), (1, 3));
        // Each finds its own again, and the first keeps its titles.
        assert_eq!(import(&mine), HistoryChanges::default());
        assert_eq!(import(&theirs), HistoryChanges::default());
        let titles: Vec<_> = lib
            .play_history_entries()
            .expect("entries")
            .into_iter()
            .filter_map(|e| e.entry.title)
            .collect();
        assert_eq!(titles, ["a", "x", "b", "y", "z"]);
    }

    #[test]
    fn a_label_goes_on_every_entry_and_can_be_changed_and_cleared() {
        let lib = Library::open_in_memory().expect("open");
        lib.import_play_history(
            DjApp::Serato,
            &[source(1)],
            1,
            &[session(vec![entry(1000, "a"), entry(1200, "b")])],
        )
        .expect("import");
        let ids: Vec<i64> = lib
            .play_history_entries()
            .expect("entries")
            .iter()
            .map(|e| e.id)
            .collect();
        lib.label_play_history_entries(&ids[1..], Some(SetLabel::Practice))
            .expect("label");
        lib.label_play_history_entries(&ids, Some(SetLabel::Ignored))
            .expect("label");
        let labels = lib.play_history_labels().expect("labels");
        assert_eq!(
            labels,
            HashMap::from([(ids[0], SetLabel::Ignored), (ids[1], SetLabel::Ignored)])
        );
        lib.label_play_history_entries(&ids, None).expect("clear");
        assert!(lib.play_history_labels().expect("labels").is_empty());
    }
}
