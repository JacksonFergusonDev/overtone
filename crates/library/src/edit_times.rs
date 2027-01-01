//! When each editable thing last changed, for deciding between edits made on
//! different devices.
//!
//! The rule is last write wins, per Vibe assignment, per field override, and
//! per review. The times are on this machine's clock. A trigger records when a
//! row changed here. An edit that arrives from another device carries the time
//! it was made (already converted to this clock), and the `*_at` functions here
//! store that time instead, so an edit made earlier but synced later does not
//! overtake one made later.
//!
//! Removals leave tombstones (see migration 0020), because a removed row has no
//! time of its own. A track or Vibe that is itself deleted leaves none.

use overtone_model::{DeviceId, MetadataField, TrackId, UnixMillis, VibeId};
use rusqlite::{OptionalExtension, params};

use crate::{Library, LibraryError};

impl Library {
    /// When the pair was last assigned or unassigned: the later of the
    /// assignment's time and its tombstone's. `None` if neither exists.
    pub fn vibe_pair_changed_at(
        &self,
        track: TrackId,
        vibe: VibeId,
    ) -> Result<Option<UnixMillis>, LibraryError> {
        Ok(self.conn.query_row(
            // Scalar `max` is NULL if either side is, so each is defaulted.
            "SELECT NULLIF(max( \
                COALESCE((SELECT added_at FROM track_vibes \
                          WHERE track_id = ?1 AND vibe_id = ?2), -1), \
                COALESCE((SELECT removed_at FROM track_vibe_tombstones \
                          WHERE track_id = ?1 AND vibe_id = ?2), -1)), -1)",
            params![track.0, vibe.0],
            |row| row.get(0),
        )?)
    }

    /// [`Self::assign_vibe`] for an edit made at `at`.
    pub fn assign_vibe_at(
        &self,
        tracks: &[TrackId],
        vibe: VibeId,
        at: UnixMillis,
    ) -> Result<(), LibraryError> {
        let tx = self.write_tx()?;
        self.assign_vibe(tracks, vibe)?;
        for track in tracks {
            tx.execute(
                "UPDATE track_vibes SET added_at = ?3 WHERE track_id = ?1 AND vibe_id = ?2",
                params![track.0, vibe.0, at],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// [`Self::unassign_vibe`] for an edit made at `at`. Leaves a tombstone
    /// with that time even when the track was not in the Vibe, so an older
    /// assignment that arrives later is refused.
    pub fn unassign_vibe_at(
        &self,
        tracks: &[TrackId],
        vibe: VibeId,
        at: UnixMillis,
    ) -> Result<(), LibraryError> {
        let tx = self.write_tx()?;
        self.unassign_vibe(tracks, vibe)?;
        for track in tracks {
            tx.execute(
                "INSERT INTO track_vibe_tombstones (track_id, vibe_id, removed_at) \
                 SELECT ?1, ?2, ?3 \
                 WHERE EXISTS (SELECT 1 FROM tracks WHERE id = ?1) \
                   AND EXISTS (SELECT 1 FROM vibes WHERE id = ?2) \
                 ON CONFLICT (track_id, vibe_id) DO UPDATE SET removed_at = excluded.removed_at",
                params![track.0, vibe.0, at],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// When the field's override was last set or cleared: the later of the
    /// override's `set_at` and its tombstone's `cleared_at`.
    pub fn field_override_changed_at(
        &self,
        track: TrackId,
        field: MetadataField,
    ) -> Result<Option<UnixMillis>, LibraryError> {
        Ok(self.conn.query_row(
            "SELECT NULLIF(max( \
                COALESCE((SELECT set_at FROM track_field_overrides \
                          WHERE track_id = ?1 AND field = ?2), -1), \
                COALESCE((SELECT cleared_at FROM field_override_tombstones \
                          WHERE track_id = ?1 AND field = ?2), -1)), -1)",
            params![track.0, field.as_str()],
            |row| row.get(0),
        )?)
    }

    /// [`Self::clear_field_override`] for an edit made at `at`. Leaves a
    /// tombstone with that time even when there was no override.
    pub fn clear_field_override_at(
        &self,
        track: TrackId,
        field: MetadataField,
        at: UnixMillis,
    ) -> Result<bool, LibraryError> {
        let tx = self.write_tx()?;
        let had = self.clear_field_override(track, field)?;
        tx.execute(
            "INSERT INTO field_override_tombstones (track_id, field, cleared_at) \
             SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM tracks WHERE id = ?1) \
             ON CONFLICT (track_id, field) DO UPDATE SET cleared_at = excluded.cleared_at",
            params![track.0, field.as_str(), at],
        )?;
        tx.commit()?;
        Ok(had)
    }

    /// When the track's review last changed, including a reset to Unreviewed.
    /// `None` if it never has.
    pub fn review_changed_at(&self, track: TrackId) -> Result<Option<UnixMillis>, LibraryError> {
        let times: Option<(Option<UnixMillis>, Option<UnixMillis>)> = self
            .conn
            .query_row(
                "SELECT review_changed_at, reviewed_at FROM quality_reports WHERE track_id = ?1",
                [track.0],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(times.and_then(|(changed, reviewed)| changed.max(reviewed)))
    }

    /// Which device made the last edit to `what` on `track` that came from a
    /// device, and the time it was stored with. If that is not the time the
    /// thing last changed, someone else has changed it since.
    pub fn companion_edit_author(
        &self,
        track: TrackId,
        what: &str,
    ) -> Result<Option<(DeviceId, UnixMillis)>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT device_id, edited_at FROM companion_edit_authors \
                 WHERE track_id = ?1 AND what = ?2",
                params![track.0, what],
                |row| Ok((DeviceId::new(row.get::<_, String>(0)?), row.get(1)?)),
            )
            .optional()?)
    }

    /// Remembers that `device` edited `what` on `track`, stored as made at `at`.
    pub fn set_companion_edit_author(
        &self,
        track: TrackId,
        what: &str,
        device: &DeviceId,
        at: UnixMillis,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO companion_edit_authors (track_id, what, device_id, edited_at) \
             SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM tracks WHERE id = ?1) \
             ON CONFLICT (track_id, what) DO UPDATE SET \
                 device_id = excluded.device_id, edited_at = excluded.edited_at",
            params![track.0, what, device.as_str(), at],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use overtone_model::{QualityReport, QualityVerdict, ReviewStatus, VibePath};

    use super::*;
    use crate::now_millis;
    use crate::tracks::tests::scanned;

    fn lib_with_track() -> (Library, TrackId, VibeId) {
        let lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        let vibe = lib
            .create_vibe(&VibePath::parse("Dubs").expect("path"))
            .expect("vibe")
            .id;
        (lib, track, vibe)
    }

    fn report() -> QualityReport {
        QualityReport {
            verdict: QualityVerdict::Warning,
            cutoff_hz: None,
            confidence: None,
            reason: None,
            analyzer_version: 1,
            analyzed_at: 1,
            review: ReviewStatus::Unreviewed,
            reviewed_at: None,
            spectral_verdict: None,
            spectral_confidence: None,
            model: None,
            bit_depth_padded: false,
        }
    }

    fn near_now(at: UnixMillis) -> bool {
        (now_millis() - at).abs() < 5_000
    }

    fn count(lib: &Library, table: &str) -> i64 {
        lib.conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .expect("count")
    }

    #[test]
    fn triggers_stamp_the_time_of_a_removal_here() {
        let (lib, track, vibe) = lib_with_track();
        lib.assign_vibe(&[track], vibe).expect("assign");
        let assigned = lib
            .vibe_pair_changed_at(track, vibe)
            .expect("t")
            .expect("some");
        assert!(near_now(assigned), "{assigned}");

        lib.unassign_vibe(&[track], vibe).expect("unassign");
        let removed = lib
            .vibe_pair_changed_at(track, vibe)
            .expect("t")
            .expect("some");
        // The removal is stamped by SQLite's clock, which ticks every 15.6 ms
        // on Windows, and the assignment by Rust's precise one.
        assert!(
            near_now(removed) && removed + 20 >= assigned,
            "{removed} {assigned}"
        );

        // Assigning again clears the tombstone.
        lib.assign_vibe(&[track], vibe).expect("assign");
        assert_eq!(count(&lib, "track_vibe_tombstones"), 0);

        let field = MetadataField::Title;
        lib.set_user_field(track, field, Some("x")).expect("set");
        lib.clear_field_override(track, field).expect("clear");
        let cleared = lib
            .field_override_changed_at(track, field)
            .expect("t")
            .expect("some");
        assert!(near_now(cleared));
        lib.set_user_field(track, field, Some("y")).expect("set");
        assert_eq!(count(&lib, "field_override_tombstones"), 0);
    }

    #[test]
    fn edits_from_a_device_keep_the_time_they_were_made() {
        let (lib, track, vibe) = lib_with_track();
        lib.assign_vibe_at(&[track], vibe, 1_000).expect("assign");
        assert_eq!(
            lib.vibe_pair_changed_at(track, vibe).expect("t"),
            Some(1_000)
        );
        lib.unassign_vibe_at(&[track], vibe, 2_000)
            .expect("unassign");
        assert_eq!(
            lib.vibe_pair_changed_at(track, vibe).expect("t"),
            Some(2_000)
        );
        // Unassigning something not assigned still records when.
        lib.unassign_vibe_at(&[track], vibe, 3_000).expect("again");
        assert_eq!(
            lib.vibe_pair_changed_at(track, vibe).expect("t"),
            Some(3_000)
        );

        let field = MetadataField::Artist;
        lib.set_user_field_at(track, field, Some("A"), 4_000)
            .expect("set");
        assert_eq!(
            lib.field_override_changed_at(track, field).expect("t"),
            Some(4_000)
        );
        lib.clear_field_override_at(track, field, 5_000)
            .expect("clear");
        assert_eq!(
            lib.field_override_changed_at(track, field).expect("t"),
            Some(5_000)
        );
        // Clearing what is not set records when too.
        lib.clear_field_override_at(track, MetadataField::Album, 6_000)
            .expect("clear");
        assert_eq!(
            lib.field_override_changed_at(track, MetadataField::Album)
                .expect("t"),
            Some(6_000)
        );

        lib.save_quality_report(track, &report()).expect("report");
        assert_eq!(lib.review_changed_at(track).expect("t"), None);
        lib.set_review_at(track, ReviewStatus::VerifiedOk, 7_000)
            .expect("review");
        assert_eq!(lib.review_changed_at(track).expect("t"), Some(7_000));
        // A reset has a time too, which `reviewed_at` could not hold.
        lib.set_review_at(track, ReviewStatus::Unreviewed, 8_000)
            .expect("reset");
        assert_eq!(lib.review_changed_at(track).expect("t"), Some(8_000));
        // The desktop's own review is stamped by the trigger.
        lib.set_review(track, ReviewStatus::ReplaceWanted)
            .expect("review");
        assert!(near_now(
            lib.review_changed_at(track).expect("t").expect("some")
        ));
    }

    #[test]
    fn deleting_a_vibe_or_a_track_leaves_no_tombstones() {
        let (lib, track, vibe) = lib_with_track();
        let other = lib
            .create_vibe(&VibePath::parse("Rollers").expect("path"))
            .expect("vibe")
            .id;
        lib.assign_vibe(&[track], vibe).expect("assign");
        lib.assign_vibe(&[track], other).expect("assign");
        lib.set_user_field(track, MetadataField::Title, Some("x"))
            .expect("set");

        // A Vibe deleted with its assignments (a cascade).
        lib.delete_vibe(vibe).expect("delete vibe");
        assert_eq!(
            count(&lib, "track_vibe_tombstones"),
            0,
            "no tombstone for a deleted Vibe"
        );
        assert_eq!(lib.vibe_pair_changed_at(track, vibe).expect("t"), None);

        // A track deleted with everything on it.
        lib.unassign_vibe(&[track], other).expect("unassign");
        lib.clear_field_override(track, MetadataField::Title)
            .expect("clear");
        assert_eq!(
            count(&lib, "track_vibe_tombstones"),
            1,
            "a plain unassign does"
        );
        assert_eq!(
            count(&lib, "field_override_tombstones"),
            1,
            "a plain clear does"
        );
        lib.assign_vibe(&[track], other).expect("assign");
        lib.set_user_field(track, MetadataField::Artist, Some("a"))
            .expect("set");
        lib.forget_track(track).expect("forget");
        assert_eq!(count(&lib, "track_vibe_tombstones"), 0);
        assert_eq!(count(&lib, "field_override_tombstones"), 0);
    }

    #[test]
    fn cascade_deletes_leave_no_tombstones_for_a_vibe_with_a_cleared_pair() {
        // A pair unassigned earlier has a tombstone; deleting its Vibe or track
        // removes that tombstone too, so none outlive what they describe.
        let (lib, track, vibe) = lib_with_track();
        lib.assign_vibe(&[track], vibe).expect("assign");
        lib.unassign_vibe(&[track], vibe).expect("unassign");
        assert_eq!(count(&lib, "track_vibe_tombstones"), 1);
        lib.delete_vibe(vibe).expect("delete");
        assert_eq!(count(&lib, "track_vibe_tombstones"), 0);

        let again = lib
            .create_vibe(&VibePath::parse("Dubs").expect("path"))
            .expect("vibe")
            .id;
        lib.assign_vibe(&[track], again).expect("assign");
        lib.unassign_vibe(&[track], again).expect("unassign");
        lib.forget_track(track).expect("forget");
        assert_eq!(count(&lib, "track_vibe_tombstones"), 0);
    }

    #[test]
    fn a_deleted_vibes_id_is_never_given_to_another_vibe() {
        let (lib, _, first) = lib_with_track();
        lib.delete_vibe(first).expect("delete");
        let second = lib
            .create_vibe(&VibePath::parse("Rollers").expect("path"))
            .expect("vibe")
            .id;
        assert_ne!(first, second, "SQLite would have reused the id");
        assert!(second.0 > first.0);
    }

    #[test]
    fn local_edits_clear_remembered_device_author() {
        let (lib, track, vibe) = lib_with_track();
        lib.save_quality_report(track, &report()).expect("report");

        let vibe_key = format!("vibe:{}", vibe.0);
        lib.set_companion_edit_author(track, &vibe_key, &DeviceId::new("phone"), 1_000)
            .expect("author");
        lib.assign_vibe(&[track], vibe).expect("assign");
        assert_eq!(
            lib.companion_edit_author(track, &vibe_key).expect("check"),
            None
        );

        lib.set_companion_edit_author(track, &vibe_key, &DeviceId::new("phone"), 2_000)
            .expect("author");
        lib.unassign_vibe(&[track], vibe).expect("unassign");
        assert_eq!(
            lib.companion_edit_author(track, &vibe_key).expect("check"),
            None
        );

        let field = MetadataField::Title;
        let field_key = format!("field:{}", field.as_str());
        lib.set_companion_edit_author(track, &field_key, &DeviceId::new("phone"), 3_000)
            .expect("author");
        lib.set_user_field(track, field, Some("First"))
            .expect("insert override");
        assert_eq!(
            lib.companion_edit_author(track, &field_key).expect("check"),
            None
        );

        lib.set_companion_edit_author(track, &field_key, &DeviceId::new("phone"), 4_000)
            .expect("author");
        lib.set_user_field(track, field, Some("Second"))
            .expect("update override");
        assert_eq!(
            lib.companion_edit_author(track, &field_key).expect("check"),
            None
        );

        lib.set_companion_edit_author(track, &field_key, &DeviceId::new("phone"), 5_000)
            .expect("author");
        lib.clear_field_override(track, field)
            .expect("clear override");
        assert_eq!(
            lib.companion_edit_author(track, &field_key).expect("check"),
            None
        );

        lib.set_companion_edit_author(track, "review", &DeviceId::new("phone"), 6_000)
            .expect("author");
        lib.set_review(track, ReviewStatus::ReplaceWanted)
            .expect("review");
        assert_eq!(
            lib.companion_edit_author(track, "review").expect("check"),
            None
        );
    }
}
