//! The value a tag field had before Overtone first wrote it, so tag
//! mirroring can be reverted. Only the first original is kept per field.
//!
//! The row for a field holds the value the scanner read. A second row,
//! under `raw:` and the field's name, holds what Overtone's writes changed in
//! the file, in a form only the tag writer reads. Keeping it in its own row
//! means a version of Overtone that predates it still restores the value.
//! Such a version deletes only the first row, so the second counts only while
//! both carry the same `captured_at`.

use overtone_model::{MetadataField, TrackId, UnixMillis};
use rusqlite::{OptionalExtension, params};

use crate::{Library, LibraryError, now_millis};

fn raw_field(field: MetadataField) -> String {
    format!("raw:{field}")
}

/// A tag field's value from before Overtone first changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagSnapshot {
    pub track_id: TrackId,
    pub field: MetadataField,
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
        field: MetadataField,
        original: Option<&str>,
    ) -> Result<bool, LibraryError> {
        self.insert_snapshot(track, field, original, now_millis())
    }

    fn insert_snapshot(
        &self,
        track: TrackId,
        field: MetadataField,
        original: Option<&str>,
        captured_at: UnixMillis,
    ) -> Result<bool, LibraryError> {
        let inserted = self
            .conn
            .execute(
                "INSERT OR IGNORE INTO tag_snapshots (track_id, field, original_value, captured_at) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![track.0, field.as_str(), original, captured_at],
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
        field: MetadataField,
        original: Option<&str>,
        raw: &str,
    ) -> Result<bool, LibraryError> {
        let captured_at = now_millis();
        let transaction = self.write_tx()?;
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
        field: MetadataField,
        raw: &str,
    ) -> Result<bool, LibraryError> {
        let updated = self.conn.execute(
            "UPDATE tag_snapshots SET original_value = ?3 \
             WHERE track_id = ?1 AND field = ?2 AND captured_at = \
             (SELECT captured_at FROM tag_snapshots WHERE track_id = ?1 AND field = ?4)",
            params![track.0, raw_field(field), raw, field.as_str()],
        )?;
        Ok(updated == 1)
    }

    /// The `raw` kept with the snapshot of `field`, if it has one.
    pub fn tag_original_raw(
        &self,
        track: TrackId,
        field: MetadataField,
    ) -> Result<Option<String>, LibraryError> {
        let Some(snapshot) = self.tag_snapshot(track, field)? else {
            return Ok(None);
        };
        Ok(self
            .snapshot_row(track, &raw_field(field))?
            .filter(|(_, captured_at)| *captured_at == snapshot.captured_at)
            .and_then(|(raw, _)| raw))
    }

    pub fn tag_snapshot(
        &self,
        track: TrackId,
        field: MetadataField,
    ) -> Result<Option<TagSnapshot>, LibraryError> {
        Ok(self
            .snapshot_row(track, field.as_str())?
            .map(|(original_value, captured_at)| TagSnapshot {
                track_id: track,
                field,
                original_value,
                captured_at,
            }))
    }

    /// The value and time in the row stored under `name`: a field's name, or
    /// its [`raw_field`].
    fn snapshot_row(
        &self,
        track: TrackId,
        name: &str,
    ) -> Result<Option<(Option<String>, UnixMillis)>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT original_value, captured_at FROM tag_snapshots \
                 WHERE track_id = ?1 AND field = ?2",
                params![track.0, name],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    /// Tracks with a snapshot of `field`, ordered by id.
    pub fn tracks_with_tag_snapshot(
        &self,
        field: MetadataField,
    ) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id FROM tag_snapshots WHERE field = ?1 ORDER BY track_id")?;
        let ids = stmt
            .query_map([field.as_str()], |row| Ok(TrackId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Forgets the snapshot, typically after the original was written back.
    /// Returns whether one existed.
    pub fn clear_tag_snapshot(
        &self,
        track: TrackId,
        field: MetadataField,
    ) -> Result<bool, LibraryError> {
        self.conn.execute(
            "DELETE FROM tag_snapshots WHERE track_id = ?1 AND field = ?2",
            params![track.0, raw_field(field)],
        )?;
        let removed = self.conn.execute(
            "DELETE FROM tag_snapshots WHERE track_id = ?1 AND field = ?2",
            params![track.0, field.as_str()],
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
        let lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        assert!(
            lib.record_tag_snapshot(track, MetadataField::Comment, Some("8A - Energy 6"))
                .expect("record")
        );
        assert!(
            !lib.record_tag_snapshot(track, MetadataField::Comment, Some("8A - Energy 6 #warmup"))
                .expect("second record")
        );
        let snapshot = lib
            .tag_snapshot(track, MetadataField::Comment)
            .expect("get")
            .expect("exists");
        assert_eq!(snapshot.original_value.as_deref(), Some("8A - Energy 6"));
        assert_eq!(
            lib.tracks_with_tag_snapshot(MetadataField::Comment)
                .expect("list"),
            vec![track]
        );
        assert!(
            lib.clear_tag_snapshot(track, MetadataField::Comment)
                .expect("clear")
        );
        assert!(
            !lib.clear_tag_snapshot(track, MetadataField::Comment)
                .expect("clear again")
        );
        assert_eq!(
            lib.tag_snapshot(track, MetadataField::Comment)
                .expect("get"),
            None
        );
    }

    #[test]
    fn keeps_the_stored_form_only_with_the_first_original() {
        let lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        assert!(
            lib.record_tag_original(track, MetadataField::Artist, Some("A; B"), "first")
                .expect("record")
        );
        assert!(
            !lib.record_tag_original(track, MetadataField::Artist, Some("C"), "second")
                .expect("again")
        );
        assert_eq!(
            lib.tag_original_raw(track, MetadataField::Artist)
                .expect("raw"),
            Some("first".into())
        );
        assert_eq!(
            lib.tracks_with_tag_snapshot(MetadataField::Artist)
                .expect("list"),
            vec![track]
        );
        assert!(
            lib.clear_tag_snapshot(track, MetadataField::Artist)
                .expect("clear")
        );
        assert_eq!(
            lib.tag_original_raw(track, MetadataField::Artist)
                .expect("raw"),
            None
        );

        // A snapshot from an earlier version has only the value, and a later
        // write mustn't record what the file holds by then.
        lib.record_tag_snapshot(track, MetadataField::Album, Some("Old"))
            .expect("record");
        assert!(
            !lib.record_tag_original(track, MetadataField::Album, Some("New"), "later")
                .expect("again")
        );
        assert_eq!(
            lib.tag_original_raw(track, MetadataField::Album)
                .expect("raw"),
            None
        );
    }

    #[test]
    fn records_empty_originals_and_rejects_unknown_tracks() {
        let lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        lib.record_tag_snapshot(track, MetadataField::Comment, None)
            .expect("record");
        let snapshot = lib
            .tag_snapshot(track, MetadataField::Comment)
            .expect("get")
            .expect("exists");
        assert_eq!(snapshot.original_value, None);
        assert!(matches!(
            lib.record_tag_snapshot(TrackId(999), MetadataField::Comment, None),
            Err(LibraryError::NotFound { kind: "track", .. })
        ));
    }

    #[test]
    fn snapshots_cascade_when_a_track_is_forgotten() {
        let lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        lib.record_tag_snapshot(track, MetadataField::Comment, Some("x"))
            .expect("record");
        lib.forget_track(track).expect("forget");
        assert!(
            lib.tracks_with_tag_snapshot(MetadataField::Comment)
                .expect("list")
                .is_empty()
        );
    }

    #[test]
    fn a_leftover_stored_form_is_not_used() {
        let lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        lib.record_tag_original(track, MetadataField::Artist, Some("A"), "first")
            .expect("record");
        // An older version restores, deleting only the row it knows, and
        // later writes again.
        lib.conn
            .execute("DELETE FROM tag_snapshots WHERE field = 'artist'", [])
            .expect("old clear");
        lib.record_tag_snapshot(track, MetadataField::Artist, Some("B"))
            .expect("old record");
        lib.conn
            .execute(
                "UPDATE tag_snapshots SET captured_at = captured_at + 1 WHERE field = 'artist'",
                [],
            )
            .expect("later");
        assert_eq!(
            lib.tag_original_raw(track, MetadataField::Artist)
                .expect("raw"),
            None
        );
        assert!(
            !lib.update_tag_original_raw(track, MetadataField::Artist, "second")
                .expect("update")
        );
        assert!(
            !lib.record_tag_original(track, MetadataField::Artist, Some("C"), "third")
                .expect("record")
        );
        assert_eq!(
            lib.tag_original_raw(track, MetadataField::Artist)
                .expect("raw"),
            None
        );

        // The next new snapshot replaces the leftover.
        lib.conn
            .execute("DELETE FROM tag_snapshots WHERE field = 'artist'", [])
            .expect("old clear");
        assert!(
            lib.record_tag_original(track, MetadataField::Artist, Some("D"), "fourth")
                .expect("record")
        );
        assert_eq!(
            lib.tag_original_raw(track, MetadataField::Artist)
                .expect("raw"),
            Some("fourth".into())
        );
    }

    #[test]
    fn the_stored_form_is_replaced_and_cleared_with_its_snapshot() {
        let lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        lib.record_tag_original(track, MetadataField::Artist, Some("A"), "first")
            .expect("record");
        assert!(
            lib.update_tag_original_raw(track, MetadataField::Artist, "second")
                .expect("update")
        );
        assert_eq!(
            lib.tag_original_raw(track, MetadataField::Artist)
                .expect("raw"),
            Some("second".into())
        );
        assert!(
            lib.clear_tag_snapshot(track, MetadataField::Artist)
                .expect("clear")
        );
        assert_eq!(lib.snapshot_row(track, "raw:artist").expect("get"), None);
    }
}
