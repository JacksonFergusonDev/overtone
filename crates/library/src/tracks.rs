use std::collections::HashMap;

use overtone_model::{
    AudioFormat, AudioProperties, EmbeddedKeyBpm, KeyBpm, KeyBpmSource, QualityReport, Track,
    TrackId, TrackTags, UnixMillis, VibeId,
};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{Library, LibraryError, now_millis, quality};

/// What a scan read from one file, ready to store.
#[derive(Debug, Clone, PartialEq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ScannedTrack {
    pub path: String,
    pub file_size: u64,
    pub modified_at: UnixMillis,
    pub audio_hash: Option<String>,
    pub properties: AudioProperties,
    pub tags: TrackTags,
    /// Key and BPM found in the file outside the standard tags.
    #[serde(default)]
    pub embedded: EmbeddedKeyBpm,
}

/// What `upsert_scanned` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum UpsertOutcome {
    Inserted,
    Updated,
    /// Size and modification time matched the stored record; nothing changed
    /// except clearing a missing flag.
    Unchanged,
}

/// The stored file facts a rescan compares against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFileState {
    pub id: TrackId,
    pub path: String,
    pub file_size: u64,
    pub modified_at: UnixMillis,
    pub missing_since: Option<UnixMillis>,
    /// Version of the metadata reader that last read the file, or 0 if no scan
    /// said.
    pub reader_version: u32,
}

const TRACK_COLUMNS: &str = "id, path, file_size, modified_at, audio_hash, format, \
    sample_rate_hz, bit_depth, channels, bitrate_kbps, duration_ms, title, artist, album, \
    album_artist, remixer, label, genre, year, bpm, musical_key, comment, grouping, added_at, \
    missing_since, catalog_number, isrc, release_date, track_number, disc_number, embedded_bpm, \
    embedded_bpm_source, embedded_key, embedded_key_source";

/// Borrowed repository view for track records, file states, and duplicates.
#[derive(Clone, Copy)]
pub struct TracksRepo<'a> {
    library: &'a Library,
}

impl<'a> TracksRepo<'a> {
    pub(crate) fn new(library: &'a Library) -> Self {
        Self { library }
    }

    /// Inserts or refreshes the record for a scanned file, matched by exact path.
    pub fn upsert_scanned(
        &self,
        scanned: &ScannedTrack,
    ) -> Result<(TrackId, UpsertOutcome), LibraryError> {
        let tx = self.library.write_tx()?;
        let result = upsert_in(&tx, scanned, now_millis(), false)?;
        tx.commit()?;
        Ok(result)
    }

    /// Applies many scan results in one transaction.
    pub fn upsert_scanned_batch(
        &self,
        scanned: &[ScannedTrack],
    ) -> Result<Vec<(TrackId, UpsertOutcome)>, LibraryError> {
        self.upsert_scanned_batch_with(scanned, false)
    }

    /// Like [`Self::upsert_scanned_batch`], but with `refresh` every existing
    /// record is rewritten even when size and modification time match, for
    /// rescans after the metadata reader improves.
    pub fn upsert_scanned_batch_with(
        &self,
        scanned: &[ScannedTrack],
        refresh: bool,
    ) -> Result<Vec<(TrackId, UpsertOutcome)>, LibraryError> {
        let now = now_millis();
        let tx = self.library.write_tx()?;
        let results = scanned
            .iter()
            .map(|track| upsert_in(&tx, track, now, refresh))
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit()?;
        Ok(results)
    }

    /// [`Self::upsert_scanned_batch_with`] for files read by version
    /// `reader_version` of the metadata reader, which is remembered for every
    /// record written (see [`StoredFileState::reader_version`]).
    pub fn upsert_read_batch(
        &self,
        scanned: &[ScannedTrack],
        refresh: bool,
        reader_version: u32,
    ) -> Result<Vec<(TrackId, UpsertOutcome)>, LibraryError> {
        let now = now_millis();
        let tx = self.library.write_tx()?;
        let excluded = self.library.set_folders()?;
        let results = scanned
            .iter()
            .filter(|track| {
                !excluded
                    .iter()
                    .any(|root| std::path::Path::new(&track.path).starts_with(root))
            })
            .map(|track| {
                let (id, outcome) = upsert_in(&tx, track, now, refresh)?;
                if outcome != UpsertOutcome::Unchanged {
                    tx.execute(
                        "UPDATE tracks SET reader_version = ?2 \
                         WHERE id = ?1 AND reader_version <> ?2",
                        params![id.0, reader_version],
                    )?;
                }
                Ok((id, outcome))
            })
            .collect::<Result<Vec<_>, LibraryError>>()?;
        tx.commit()?;
        Ok(results)
    }

    /// The highest track ID handed out so far. IDs are never reused, so a track
    /// added from now on has a higher one.
    pub fn newest_track_id(&self) -> Result<TrackId, LibraryError> {
        Ok(TrackId(self.library.conn.query_row(
            "SELECT high FROM track_id_high_water WHERE id = 1",
            [],
            |row| row.get(0),
        )?))
    }

    pub fn track(&self, id: TrackId) -> Result<Track, LibraryError> {
        let sql = format!("SELECT {TRACK_COLUMNS} FROM tracks WHERE id = ?1");
        let mut track = self
            .library
            .conn
            .query_row(&sql, [id.0], track_from_row)
            .optional()?
            .ok_or(LibraryError::NotFound {
                kind: "track",
                id: id.0,
            })??;
        track.vibes = self.library.vibe_ids_for(id)?;
        track.quality = quality::report_for(&self.library.conn, id)?;
        let mut imported = self.library.dj_key_bpm_for(id)?;
        imported.extend(self.library.analyzed_key_bpm_for(id)?);
        if !imported.is_empty() {
            track.key_bpm = track.key_bpm.with_readings(&imported);
        }
        track.key_bpm.bpm_review = self.library.grid_review_for(id)?;
        Ok(track)
    }

    /// Looks up a track by its exact stored path.
    pub fn track_by_path(&self, path: &str) -> Result<Option<Track>, LibraryError> {
        let id: Option<i64> = self
            .library
            .conn
            .query_row("SELECT id FROM tracks WHERE path = ?1", [path], |row| {
                row.get(0)
            })
            .optional()?;
        id.map(|id| self.track(TrackId(id))).transpose()
    }

    /// Every track, including missing ones, ordered by path, with vibes and
    /// quality reports attached.
    pub fn tracks(&self) -> Result<Vec<Track>, LibraryError> {
        let sql = format!("SELECT {TRACK_COLUMNS} FROM tracks ORDER BY path");
        let mut stmt = self.library.conn.prepare(&sql)?;
        let mut tracks = stmt
            .query_map([], track_from_row)?
            .map(|row| row?)
            .collect::<Result<Vec<_>, LibraryError>>()?;

        let mut vibes: HashMap<i64, Vec<VibeId>> = HashMap::new();
        let mut stmt = self
            .library
            .conn
            .prepare("SELECT track_id, vibe_id FROM track_vibes ORDER BY track_id, vibe_id")?;
        for row in stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))? {
            let (track, vibe) = row?;
            vibes.entry(track).or_default().push(VibeId(vibe));
        }
        let mut reports = quality::all_reports(&self.library.conn)?;
        let mut imported = self.library.all_dj_key_bpm()?;
        for (track, reading) in self.library.all_analyzed_key_bpm()? {
            imported.entry(track).or_default().push(reading);
        }
        let reviews = self.library.all_grid_reviews()?;
        for track in &mut tracks {
            track.vibes = vibes.remove(&track.id.0).unwrap_or_default();
            track.quality = reports.remove(&track.id);
            if let Some(readings) = imported.remove(&track.id) {
                track.key_bpm = track.key_bpm.with_readings(&readings);
            }
            track.key_bpm.bpm_review = reviews.get(&track.id).copied();
        }
        Ok(tracks)
    }

    /// Paths and ids of tracks whose path lies inside `root` (a folder path
    /// without trailing slash), compared literally.
    pub fn track_paths_under(&self, root: &str) -> Result<Vec<(TrackId, String)>, LibraryError> {
        let folder = root.trim_end_matches(std::path::is_separator);
        let mut stmt = self.library.conn.prepare(
            "SELECT id, path FROM tracks WHERE ?1 = '' OR (substr(path, 1, length(?1)) = ?1 \
             AND substr(path, length(?1) + 1, 1) IN ('/', ?2)) ORDER BY path",
        )?;
        let rows = stmt
            .query_map([folder, std::path::MAIN_SEPARATOR_STR], |row| {
                Ok((TrackId(row.get(0)?), row.get(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// What a rescan needs to tell whether each file under `root` changed,
    /// without loading tags, vibes, or reports. `root` is matched like
    /// [`Library::track_paths_under`].
    pub fn file_states_under(&self, root: &str) -> Result<Vec<StoredFileState>, LibraryError> {
        let folder = root.trim_end_matches(std::path::is_separator);
        let mut stmt = self.library.conn.prepare(
            "SELECT id, path, file_size, modified_at, missing_since, reader_version FROM tracks \
             WHERE ?1 = '' OR (substr(path, 1, length(?1)) = ?1 \
             AND substr(path, length(?1) + 1, 1) IN ('/', ?2)) ORDER BY path",
        )?;
        let rows = stmt
            .query_map([folder, std::path::MAIN_SEPARATOR_STR], |row| {
                Ok(StoredFileState {
                    id: TrackId(row.get(0)?),
                    path: row.get(1)?,
                    file_size: row.get(2)?,
                    modified_at: row.get(3)?,
                    missing_since: row.get(4)?,
                    reader_version: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Marks tracks as missing (or found again with `None`). Records and their
    /// vibes are kept.
    pub fn set_missing(
        &self,
        ids: &[TrackId],
        missing_since: Option<UnixMillis>,
    ) -> Result<(), LibraryError> {
        let tx = self.library.write_tx()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE tracks SET missing_since = ?2, updated_at = ?3 WHERE id = ?1 \
                 AND missing_since IS NOT ?2",
            )?;
            let now = now_millis();
            for id in ids {
                stmt.execute(params![id.0, missing_since, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Other tracks with the same audio hash as `id`.
    pub fn duplicates_of(&self, id: TrackId) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT other.id FROM tracks AS this JOIN tracks AS other \
             ON other.audio_hash = this.audio_hash AND other.id != this.id \
             WHERE this.id = ?1 AND this.audio_hash IS NOT NULL ORDER BY other.id",
        )?;
        let ids = stmt
            .query_map([id.0], |row| Ok(TrackId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Removes a track's record (never its file). Vibes and reports cascade.
    pub fn forget_track(&self, id: TrackId) -> Result<(), LibraryError> {
        let tx = self.library.write_tx()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?1)",
            [id.0],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(LibraryError::NotFound {
                kind: "track",
                id: id.0,
            });
        }
        self.library.backup_before_bulk_edit()?;
        tx.execute("DELETE FROM tracks WHERE id = ?1", [id.0])?;
        tx.commit()?;
        Ok(())
    }
}

impl Library {
    /// Returns a borrowed repository view for track persistence.
    pub fn tracks_repo(&self) -> TracksRepo<'_> {
        TracksRepo::new(self)
    }

    /// Inserts or refreshes the record for a scanned file, matched by exact path.
    pub fn upsert_scanned(
        &self,
        scanned: &ScannedTrack,
    ) -> Result<(TrackId, UpsertOutcome), LibraryError> {
        self.tracks_repo().upsert_scanned(scanned)
    }

    /// Applies many scan results in one transaction.
    pub fn upsert_scanned_batch(
        &self,
        scanned: &[ScannedTrack],
    ) -> Result<Vec<(TrackId, UpsertOutcome)>, LibraryError> {
        self.tracks_repo().upsert_scanned_batch(scanned)
    }

    /// Like [`Self::upsert_scanned_batch`], but with `refresh` every existing
    /// record is rewritten even when size and modification time match, for
    /// rescans after the metadata reader improves.
    pub fn upsert_scanned_batch_with(
        &self,
        scanned: &[ScannedTrack],
        refresh: bool,
    ) -> Result<Vec<(TrackId, UpsertOutcome)>, LibraryError> {
        self.tracks_repo()
            .upsert_scanned_batch_with(scanned, refresh)
    }

    /// [`Self::upsert_scanned_batch_with`] for files read by version
    /// `reader_version` of the metadata reader, which is remembered for every
    /// record written (see [`StoredFileState::reader_version`]).
    pub fn upsert_read_batch(
        &self,
        scanned: &[ScannedTrack],
        refresh: bool,
        reader_version: u32,
    ) -> Result<Vec<(TrackId, UpsertOutcome)>, LibraryError> {
        self.tracks_repo()
            .upsert_read_batch(scanned, refresh, reader_version)
    }

    /// The highest track ID handed out so far. IDs are never reused, so a track
    /// added from now on has a higher one.
    pub fn newest_track_id(&self) -> Result<TrackId, LibraryError> {
        self.tracks_repo().newest_track_id()
    }

    pub fn track(&self, id: TrackId) -> Result<Track, LibraryError> {
        self.tracks_repo().track(id)
    }

    /// Looks up a track by its exact stored path.
    pub fn track_by_path(&self, path: &str) -> Result<Option<Track>, LibraryError> {
        self.tracks_repo().track_by_path(path)
    }

    /// Every track, including missing ones, ordered by path, with vibes and
    /// quality reports attached.
    pub fn tracks(&self) -> Result<Vec<Track>, LibraryError> {
        self.tracks_repo().tracks()
    }

    /// Paths and ids of tracks whose path lies inside `root` (a folder path
    /// without trailing slash), compared literally.
    pub fn track_paths_under(&self, root: &str) -> Result<Vec<(TrackId, String)>, LibraryError> {
        self.tracks_repo().track_paths_under(root)
    }

    /// What a rescan needs to tell whether each file under `root` changed,
    /// without loading tags, vibes, or reports. `root` is matched like
    /// [`Library::track_paths_under`].
    pub fn file_states_under(&self, root: &str) -> Result<Vec<StoredFileState>, LibraryError> {
        self.tracks_repo().file_states_under(root)
    }

    /// Marks tracks as missing (or found again with `None`). Records and their
    /// vibes are kept.
    pub fn set_missing(
        &self,
        ids: &[TrackId],
        missing_since: Option<UnixMillis>,
    ) -> Result<(), LibraryError> {
        self.tracks_repo().set_missing(ids, missing_since)
    }

    /// Other tracks with the same audio hash as `id`.
    pub fn duplicates_of(&self, id: TrackId) -> Result<Vec<TrackId>, LibraryError> {
        self.tracks_repo().duplicates_of(id)
    }

    /// Removes a track's record (never its file). Vibes and reports cascade.
    pub fn forget_track(&self, id: TrackId) -> Result<(), LibraryError> {
        self.tracks_repo().forget_track(id)
    }
}

fn upsert_in(
    tx: &rusqlite::Connection,
    scanned: &ScannedTrack,
    now: UnixMillis,
    refresh: bool,
) -> Result<(TrackId, UpsertOutcome), LibraryError> {
    let existing: Option<(i64, u64, i64)> = tx
        .query_row(
            "SELECT id, file_size, modified_at FROM tracks WHERE path = ?1",
            [&scanned.path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;

    let p = &scanned.properties;
    let t = &scanned.tags;
    let e = &scanned.embedded;
    let format = p.format.map(AudioFormat::as_str);
    match existing {
        Some((id, size, modified))
            if !refresh && size == scanned.file_size && modified == scanned.modified_at =>
        {
            tx.execute(
                "UPDATE tracks SET missing_since = NULL WHERE id = ?1 AND missing_since IS NOT NULL",
                [id],
            )?;
            Ok((TrackId(id), UpsertOutcome::Unchanged))
        }
        Some((id, _, _)) => {
            tx.execute(
                "UPDATE tracks SET file_size = ?2, modified_at = ?3, audio_hash = ?4, format = ?5, \
                 sample_rate_hz = ?6, bit_depth = ?7, channels = ?8, bitrate_kbps = ?9, \
                 duration_ms = ?10, title = ?11, artist = ?12, album = ?13, album_artist = ?14, \
                 remixer = ?15, label = ?16, genre = ?17, year = ?18, bpm = ?19, musical_key = ?20, \
                 comment = ?21, grouping = ?22, updated_at = ?23, catalog_number = ?24, \
                 isrc = ?25, release_date = ?26, track_number = ?27, disc_number = ?28, \
                 embedded_bpm = ?29, embedded_bpm_source = ?30, embedded_key = ?31, \
                 embedded_key_source = ?32, missing_since = NULL WHERE id = ?1",
                params![
                    id,
                    scanned.file_size,
                    scanned.modified_at,
                    scanned.audio_hash,
                    format,
                    p.sample_rate_hz,
                    p.bit_depth,
                    p.channels,
                    p.bitrate_kbps,
                    p.duration_ms,
                    t.title,
                    t.artist,
                    t.album,
                    t.album_artist,
                    t.remixer,
                    t.label,
                    t.genre,
                    t.year,
                    t.bpm,
                    t.key,
                    t.comment,
                    t.grouping,
                    now,
                    t.catalog_number,
                    t.isrc,
                    t.release_date,
                    t.track_number,
                    t.disc_number,
                    e.bpm,
                    e.bpm_source.map(KeyBpmSource::as_str),
                    e.key,
                    e.key_source.map(KeyBpmSource::as_str),
                ],
            )?;
            Ok((TrackId(id), UpsertOutcome::Updated))
        }
        None => {
            tx.execute(
                // One past the highest id ever used, so that a removed track's
                // id never comes back (see migration 0020).
                "INSERT INTO tracks (id, path, file_size, modified_at, audio_hash, format, \
                 sample_rate_hz, bit_depth, channels, bitrate_kbps, duration_ms, title, artist, \
                 album, album_artist, remixer, label, genre, year, bpm, musical_key, comment, \
                 grouping, added_at, updated_at, catalog_number, isrc, release_date, track_number, \
                 disc_number, embedded_bpm, embedded_bpm_source, embedded_key, \
                 embedded_key_source) VALUES \
                 ((SELECT high + 1 FROM track_id_high_water WHERE id = 1), ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, \
                 ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?23, ?24, ?25, ?26, ?27, \
                 ?28, ?29, ?30, ?31, ?32)",
                params![
                    scanned.path,
                    scanned.file_size,
                    scanned.modified_at,
                    scanned.audio_hash,
                    format,
                    p.sample_rate_hz,
                    p.bit_depth,
                    p.channels,
                    p.bitrate_kbps,
                    p.duration_ms,
                    t.title,
                    t.artist,
                    t.album,
                    t.album_artist,
                    t.remixer,
                    t.label,
                    t.genre,
                    t.year,
                    t.bpm,
                    t.key,
                    t.comment,
                    t.grouping,
                    now,
                    t.catalog_number,
                    t.isrc,
                    t.release_date,
                    t.track_number,
                    t.disc_number,
                    e.bpm,
                    e.bpm_source.map(KeyBpmSource::as_str),
                    e.key,
                    e.key_source.map(KeyBpmSource::as_str),
                ],
            )?;
            Ok((TrackId(tx.last_insert_rowid()), UpsertOutcome::Inserted))
        }
    }
}

/// Reads a track row. The outer `rusqlite::Result` reports column access
/// errors; the inner one reports values that don't match the schema.
fn track_from_row(row: &Row<'_>) -> rusqlite::Result<Result<Track, LibraryError>> {
    let format: Option<String> = row.get(5)?;
    let format = match format {
        None => None,
        Some(value) => match AudioFormat::parse(&value) {
            Some(format) => Some(format),
            None => {
                return Ok(Err(LibraryError::Corrupt {
                    column: "tracks.format",
                    value,
                }));
            }
        },
    };
    let source = |index: usize| -> rusqlite::Result<Option<KeyBpmSource>> {
        Ok(row
            .get::<_, Option<String>>(index)?
            .as_deref()
            .and_then(KeyBpmSource::parse))
    };
    let embedded = EmbeddedKeyBpm {
        bpm: row.get(30)?,
        bpm_source: source(31)?,
        key: row.get(32)?,
        key_source: source(33)?,
    };
    let tags = TrackTags {
        title: row.get(11)?,
        artist: row.get(12)?,
        album: row.get(13)?,
        album_artist: row.get(14)?,
        remixer: row.get(15)?,
        label: row.get(16)?,
        genre: row.get(17)?,
        year: row.get(18)?,
        bpm: row.get(19)?,
        key: row.get(20)?,
        comment: row.get(21)?,
        grouping: row.get(22)?,
        catalog_number: row.get(25)?,
        isrc: row.get(26)?,
        release_date: row.get(27)?,
        track_number: row.get(28)?,
        disc_number: row.get(29)?,
    };
    Ok(Ok(Track {
        id: TrackId(row.get(0)?),
        path: row.get(1)?,
        file_size: row.get(2)?,
        modified_at: row.get(3)?,
        audio_hash: row.get(4)?,
        properties: AudioProperties {
            format,
            sample_rate_hz: row.get(6)?,
            bit_depth: row.get(7)?,
            channels: row.get(8)?,
            bitrate_kbps: row.get(9)?,
            duration_ms: row.get(10)?,
        },
        key_bpm: KeyBpm::resolve(&tags, &embedded, &[]),
        tags,
        vibes: Vec::new(),
        quality: None::<QualityReport>,
        added_at: row.get(23)?,
        missing_since: row.get(24)?,
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn scanned(path: &str) -> ScannedTrack {
        ScannedTrack {
            path: path.to_string(),
            file_size: 1_000,
            modified_at: 1_700_000_000_000,
            audio_hash: Some(format!("hash-{path}")),
            properties: AudioProperties {
                format: Some(AudioFormat::Flac),
                sample_rate_hz: Some(44_100),
                bit_depth: Some(16),
                channels: Some(2),
                bitrate_kbps: Some(900),
                duration_ms: Some(300_000),
            },
            tags: TrackTags {
                title: Some("Title".into()),
                artist: Some("Artist".into()),
                bpm: Some(174.0),
                key: Some("8A".into()),
                ..TrackTags::default()
            },
            embedded: overtone_model::EmbeddedKeyBpm::default(),
        }
    }

    /// A transaction that reads first and takes the write lock later fails at
    /// once, without waiting, when another connection wrote in between.
    #[test]
    fn a_transaction_holds_the_write_lock_from_its_start() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("library.sqlite");
        let scan = Library::open(&path).expect("open");
        let api = Library::open(&path).expect("open");
        api.conn
            .busy_timeout(std::time::Duration::ZERO)
            .expect("timeout");

        let tx = scan.write_tx().expect("begin");
        tx.query_row("SELECT COUNT(*) FROM tracks", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect("read");
        api.set_setting("seen", &1).expect_err("must wait");
        upsert_in(&tx, &scanned("/m/a.flac"), 1, false).expect("write after reading");
        tx.commit().expect("commit");
        api.set_setting("seen", &1).expect("its turn");
    }

    #[test]
    fn inserts_then_skips_unchanged_then_updates() {
        let lib = Library::open_in_memory().expect("open");
        let first = scanned("/music/a.flac");
        let (id, outcome) = lib.upsert_scanned(&first).expect("insert");
        assert_eq!(outcome, UpsertOutcome::Inserted);

        let (same, outcome) = lib.upsert_scanned(&first).expect("rescan");
        assert_eq!((same, outcome), (id, UpsertOutcome::Unchanged));

        let mut changed = first.clone();
        changed.modified_at += 1;
        changed.tags.title = Some("New Title".into());
        let (same, outcome) = lib.upsert_scanned(&changed).expect("update");
        assert_eq!((same, outcome), (id, UpsertOutcome::Updated));

        let track = lib.track(id).expect("load");
        assert_eq!(track.tags.title.as_deref(), Some("New Title"));
        assert_eq!(track.properties.format, Some(AudioFormat::Flac));
        assert_eq!(track.tags.bpm, Some(174.0));
    }

    #[test]
    fn refresh_rewrites_unchanged_files() {
        let lib = Library::open_in_memory().expect("open");
        let mut file = scanned("/music/a.flac");
        lib.upsert_scanned(&file).expect("insert");
        file.tags.title = Some("Better Title".into());
        let results = lib
            .upsert_scanned_batch_with(std::slice::from_ref(&file), true)
            .expect("refresh");
        assert_eq!(results[0].1, UpsertOutcome::Updated);
        let track = lib.track(results[0].0).expect("load");
        assert_eq!(track.tags.title.as_deref(), Some("Better Title"));
    }

    #[test]
    fn paths_with_sql_wildcards_are_compared_literally() {
        let lib = Library::open_in_memory().expect("open");
        lib.upsert_scanned(&scanned("/music/a_b/one.flac"))
            .expect("a");
        lib.upsert_scanned(&scanned("/music/aXb/two.flac"))
            .expect("b");
        lib.upsert_scanned(&scanned("/music/a_b2/three.flac"))
            .expect("c");
        let under = lib.track_paths_under("/music/a_b").expect("query");
        assert_eq!(under.len(), 1);
        assert_eq!(under[0].1, "/music/a_b/one.flac");
        assert!(
            lib.track_by_path("/music/a%b/one.flac")
                .expect("query")
                .is_none()
        );
    }

    #[test]
    fn file_states_under_a_root_include_missing_flags() {
        let lib = Library::open_in_memory().expect("open");
        let (a, _) = lib.upsert_scanned(&scanned("/music/x/a.flac")).expect("a");
        lib.upsert_scanned(&scanned("/music/xy/b.flac")).expect("b");
        lib.set_missing(&[a], Some(9)).expect("missing");
        let states = lib.file_states_under("/music/x/").expect("states");
        assert_eq!(
            states,
            [StoredFileState {
                id: a,
                path: "/music/x/a.flac".into(),
                file_size: 1_000,
                modified_at: 1_700_000_000_000,
                missing_since: Some(9),
                reader_version: 0,
            }]
        );
    }

    #[test]
    fn missing_tracks_keep_their_record_and_clear_on_rescan() {
        let lib = Library::open_in_memory().expect("open");
        let file = scanned("/music/a.flac");
        let (id, _) = lib.upsert_scanned(&file).expect("insert");
        lib.set_missing(&[id], Some(5)).expect("mark missing");
        assert_eq!(lib.track(id).expect("load").missing_since, Some(5));
        assert_eq!(lib.summary().expect("summary").missing_count, 1);

        lib.upsert_scanned(&file).expect("found again");
        assert_eq!(lib.track(id).expect("load").missing_since, None);
    }

    #[test]
    fn finds_duplicates_by_audio_hash() {
        let lib = Library::open_in_memory().expect("open");
        let mut a = scanned("/music/a.flac");
        let mut b = scanned("/music/b.flac");
        a.audio_hash = Some("same".into());
        b.audio_hash = Some("same".into());
        let results = lib
            .upsert_scanned_batch(&[a, b, scanned("/music/c.flac")])
            .expect("batch");
        assert_eq!(
            lib.duplicates_of(results[0].0).expect("dups"),
            vec![results[1].0]
        );
        assert!(lib.duplicates_of(results[2].0).expect("dups").is_empty());
    }

    #[test]
    fn forgetting_a_track_cascades() {
        let lib = Library::open_in_memory().expect("open");
        let (id, _) = lib
            .upsert_scanned(&scanned("/music/a.flac"))
            .expect("insert");
        let vibe = lib
            .create_vibe(&"Dubs".parse().expect("vibe"))
            .expect("vibe");
        lib.assign_vibe(&[id], vibe.id).expect("assign");
        lib.forget_track(id).expect("forget");
        assert!(lib.tracks().expect("list").is_empty());
        assert_eq!(lib.vibes().expect("vibes")[0].track_count, 0);
        assert!(matches!(
            lib.forget_track(id),
            Err(LibraryError::NotFound { .. })
        ));
    }

    #[test]
    fn stores_release_details() {
        let lib = Library::open_in_memory().expect("open");
        let mut track = scanned("/m/a.flac");
        track.tags.catalog_number = Some("HOSP123".into());
        track.tags.isrc = Some("GBCFB2100001".into());
        track.tags.release_date = Some("2021-06-04".into());
        track.tags.track_number = Some("3/12".into());
        track.tags.disc_number = Some("1/2".into());
        let (id, _) = lib.upsert_scanned(&track).expect("insert");
        assert_eq!(lib.track(id).expect("track").tags, track.tags);
        track.modified_at += 1;
        track.tags.isrc = None;
        lib.upsert_scanned(&track).expect("update");
        assert_eq!(lib.track(id).expect("track").tags, track.tags);
    }
}
