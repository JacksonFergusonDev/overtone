//! The value a tag field had before Overtone first wrote it, so tag
//! mirroring can be reverted. Only the first original is kept per field.
//!
//! The row for a field holds the value the scanner read. A second row,
//! under `raw:` and the field's name, holds what Overtone's writes changed in
//! the file, in a form only the tag writer reads. Keeping it in its own row
//! means a version of Overtone that predates it still restores the value.
//! Such a version deletes only the first row, so the second counts only while
//! both carry the same `captured_at`.

use overtone_model::{TrackId, UnixMillis};
use rusqlite::{OptionalExtension, params};

use crate::{Library, LibraryError, now_millis};

/// The `tag_snapshots.field` value for the Comment tag.
pub const COMMENT_FIELD: &str = "comment";

fn raw_field(field: &str) -> String {
    format!("raw:{field}")
}

/// A tag field's value from before Overtone first changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagSnapshot {
    pub track_id: TrackId,
    pub field: String,
    /// `None` when the field was empty or absent.
    pub original_value: Option<String>,
    pub captured_at: UnixMillis,
}

impl Library {
    /// Records `original` as the value `field` had before Overtone's first
    /// write. Keeps an existing snapshot untouched, so repeated writes never
    /// overwrite the true original. Returns whether a snapshot was added.
    pub fn record_tag_snapshot(
        &self,
        track: TrackId,
        field: &str,
        original: Option<&str>,
    ) -> Result<bool, LibraryError> {
        self.insert_snapshot(track, field, original, now_millis())
    }

    fn insert_snapshot(
        &self,
        track: TrackId,
        field: &str,
        original: Option<&str>,
        captured_at: UnixMillis,
    ) -> Result<bool, LibraryError> {
        let inserted = self
            .conn
            .execute(
                "INSERT OR IGNORE INTO tag_snapshots (track_id, field, original_value, captured_at) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![track.0, field, original, captured_at],
            )
            .map_err(|err| match &err {
                rusqlite::Error::SqliteFailure(e, _)
                    if e.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY =>
                {
                    LibraryError::NotFound {
                        kind: "track",
                        id: track.0,
                    }
                }
                _ => err.into(),
            })?;
        Ok(inserted == 1)
    }

    /// [`Self::record_tag_snapshot`], also keeping `raw`, the record of what
    /// gets written. Both are added or neither: a field whose value was
    /// recorded before never gains a `raw`, which would miss earlier writes.
    pub fn record_tag_original(
        &self,
        track: TrackId,
        field: &str,
        original: Option<&str>,
        raw: &str,
    ) -> Result<bool, LibraryError> {
        let captured_at = now_millis();
        let transaction = self.conn.unchecked_transaction()?;
        let added = self.insert_snapshot(track, field, original, captured_at)?;
        if added {
            self.conn.execute(
                "INSERT OR REPLACE INTO tag_snapshots \
                 (track_id, field, original_value, captured_at) VALUES (?1, ?2, ?3, ?4)",
                params![track.0, raw_field(field), raw, captured_at],
            )?;
        }
        transaction.commit()?;
        Ok(added)
    }

    /// Replaces the `raw` kept with the snapshot of `field`, if it has one.
    /// Returns whether it did.
    pub fn update_tag_original_raw(
        &self,
        track: TrackId,
        field: &str,
        raw: &str,
    ) -> Result<bool, LibraryError> {
        let updated = self.conn.execute(
            "UPDATE tag_snapshots SET original_value = ?3 \
             WHERE track_id = ?1 AND field = ?2 AND captured_at = \
             (SELECT captured_at FROM tag_snapshots WHERE track_id = ?1 AND field = ?4)",
            params![track.0, raw_field(field), raw, field],
        )?;
        Ok(updated == 1)
    }

    /// The `raw` kept with the snapshot of `field`, if it has one.
    pub fn tag_original_raw(
        &self,
        track: TrackId,
        field: &str,
    ) -> Result<Option<String>, LibraryError> {
        let Some(snapshot) = self.tag_snapshot(track, field)? else {
            return Ok(None);
        };
        Ok(self
            .tag_snapshot(track, &raw_field(field))?
            .filter(|raw| raw.captured_at == snapshot.captured_at)
            .and_then(|raw| raw.original_value))
    }

    pub fn tag_snapshot(
        &self,
        track: TrackId,
        field: &str,
    ) -> Result<Option<TagSnapshot>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT original_value, captured_at FROM tag_snapshots \
                 WHERE track_id = ?1 AND field = ?2",
                params![track.0, field],
                |row| {
                    Ok(TagSnapshot {
                        track_id: track,
                        field: field.to_string(),
                        original_value: row.get(0)?,
                        captured_at: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// Tracks with a snapshot of `field`, ordered by id.
    pub fn tracks_with_tag_snapshot(&self, field: &str) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id FROM tag_snapshots WHERE field = ?1 ORDER BY track_id")?;
        let ids = stmt
            .query_map([field], |row| Ok(TrackId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Forgets the snapshot, typically after the original was written back.
    /// Returns whether one existed.
    pub fn clear_tag_snapshot(&self, track: TrackId, field: &str) -> Result<bool, LibraryError> {
        self.conn.execute(
            "DELETE FROM tag_snapshots WHERE track_id = ?1 AND field = ?2",
            params![track.0, raw_field(field)],
        )?;
        let removed = self.conn.execute(
            "DELETE FROM tag_snapshots WHERE track_id = ?1 AND field = ?2",
            params![track.0, field],
        )?;
        Ok(removed == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracks::tests::scanned;

    #[test]
    fn keeps_only_the_first_original() {
        let mut lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        assert!(
            lib.record_tag_snapshot(track, COMMENT_FIELD, Some("8A - Energy 6"))
                .expect("record")
        );
        assert!(
            !lib.record_tag_snapshot(track, COMMENT_FIELD, Some("8A - Energy 6 #warmup"))
                .expect("second record")
        );
        let snapshot = lib
            .tag_snapshot(track, COMMENT_FIELD)
            .expect("get")
            .expect("exists");
        assert_eq!(snapshot.original_value.as_deref(), Some("8A - Energy 6"));
        assert_eq!(
            lib.tracks_with_tag_snapshot(COMMENT_FIELD).expect("list"),
            vec![track]
        );
        assert!(lib.clear_tag_snapshot(track, COMMENT_FIELD).expect("clear"));
        assert!(
            !lib.clear_tag_snapshot(track, COMMENT_FIELD)
                .expect("clear again")
        );
        assert_eq!(lib.tag_snapshot(track, COMMENT_FIELD).expect("get"), None);
    }

    #[test]
    fn keeps_the_stored_form_only_with_the_first_original() {
        let mut lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        assert!(
            lib.record_tag_original(track, "artist", Some("A; B"), "first")
                .expect("record")
        );
        assert!(
            !lib.record_tag_original(track, "artist", Some("C"), "second")
                .expect("again")
        );
        assert_eq!(
            lib.tag_original_raw(track, "artist").expect("raw"),
            Some("first".into())
        );
        assert_eq!(
            lib.tracks_with_tag_snapshot("artist").expect("list"),
            vec![track]
        );
        assert!(lib.clear_tag_snapshot(track, "artist").expect("clear"));
        assert_eq!(lib.tag_original_raw(track, "artist").expect("raw"), None);

        // A snapshot from an earlier version has only the value, and a later
        // write mustn't record what the file holds by then.
        lib.record_tag_snapshot(track, "album", Some("Old"))
            .expect("record");
        assert!(
            !lib.record_tag_original(track, "album", Some("New"), "later")
                .expect("again")
        );
        assert_eq!(lib.tag_original_raw(track, "album").expect("raw"), None);
    }

    #[test]
    fn records_empty_originals_and_rejects_unknown_tracks() {
        let mut lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        lib.record_tag_snapshot(track, COMMENT_FIELD, None)
            .expect("record");
        let snapshot = lib
            .tag_snapshot(track, COMMENT_FIELD)
            .expect("get")
            .expect("exists");
        assert_eq!(snapshot.original_value, None);
        assert!(matches!(
            lib.record_tag_snapshot(TrackId(999), COMMENT_FIELD, None),
            Err(LibraryError::NotFound { kind: "track", .. })
        ));
    }

    #[test]
    fn snapshots_cascade_when_a_track_is_forgotten() {
        let mut lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        lib.record_tag_snapshot(track, COMMENT_FIELD, Some("x"))
            .expect("record");
        lib.forget_track(track).expect("forget");
        assert!(
            lib.tracks_with_tag_snapshot(COMMENT_FIELD)
                .expect("list")
                .is_empty()
        );
    }

    #[test]
    fn a_leftover_stored_form_is_not_used() {
        let mut lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        lib.record_tag_original(track, "artist", Some("A"), "first")
            .expect("record");
        // An older version restores, deleting only the row it knows, and
        // later writes again.
        lib.conn
            .execute("DELETE FROM tag_snapshots WHERE field = 'artist'", [])
            .expect("old clear");
        lib.record_tag_snapshot(track, "artist", Some("B"))
            .expect("old record");
        lib.conn
            .execute(
                "UPDATE tag_snapshots SET captured_at = captured_at + 1 WHERE field = 'artist'",
                [],
            )
            .expect("later");
        assert_eq!(lib.tag_original_raw(track, "artist").expect("raw"), None);
        assert!(
            !lib.update_tag_original_raw(track, "artist", "second")
                .expect("update")
        );
        assert!(
            !lib.record_tag_original(track, "artist", Some("C"), "third")
                .expect("record")
        );
        assert_eq!(lib.tag_original_raw(track, "artist").expect("raw"), None);

        // The next new snapshot replaces the leftover.
        lib.conn
            .execute("DELETE FROM tag_snapshots WHERE field = 'artist'", [])
            .expect("old clear");
        assert!(
            lib.record_tag_original(track, "artist", Some("D"), "fourth")
                .expect("record")
        );
        assert_eq!(
            lib.tag_original_raw(track, "artist").expect("raw"),
            Some("fourth".into())
        );
    }

    #[test]
    fn the_stored_form_is_replaced_and_cleared_with_its_snapshot() {
        let mut lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        lib.record_tag_original(track, "artist", Some("A"), "first")
            .expect("record");
        assert!(
            lib.update_tag_original_raw(track, "artist", "second")
                .expect("update")
        );
        assert_eq!(
            lib.tag_original_raw(track, "artist").expect("raw"),
            Some("second".into())
        );
        assert!(lib.clear_tag_snapshot(track, "artist").expect("clear"));
        assert_eq!(lib.tag_snapshot(track, "raw:artist").expect("get"), None);
    }
}
