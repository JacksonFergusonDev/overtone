//! Saved collection rules and the sources of additive vibe assignments.

use std::collections::{BTreeSet, HashMap, HashSet};

use overtone_model::{TrackId, VibeId};
use rusqlite::{OptionalExtension, params};

use crate::{Library, LibraryError};

type CollectionContributions = HashMap<String, HashSet<(TrackId, VibeId)>>;

impl Library {
    pub fn collection_profile(&self, source: &str) -> Result<Option<String>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT profile FROM collection_profiles WHERE source = ?1",
                [source],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn save_collection_profile(&self, source: &str, profile: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO collection_profiles (source, profile) VALUES (?1, ?2)
             ON CONFLICT(source) DO UPDATE SET profile = excluded.profile
             WHERE profile <> excluded.profile",
            params![source, profile],
        )?;
        Ok(())
    }

    /// Saved rules for every source whose name starts with `prefix`.
    pub fn collection_profiles_like(
        &self,
        prefix: &str,
    ) -> Result<Vec<(String, String)>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT source, profile FROM collection_profiles
             WHERE substr(source, 1, length(?1)) = ?1 ORDER BY source",
        )?;
        let rows = stmt.query_map([prefix], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Hands a source's rules and import history to `new`, which must not have
    /// any yet. Run this inside the transaction that applies the import.
    pub fn move_collection_source(&self, old: &str, new: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO collection_profiles (source, profile)
             SELECT ?2, profile FROM collection_profiles WHERE source = ?1",
            params![old, new],
        )?;
        self.conn.execute(
            "UPDATE collection_assignments SET source = ?2 WHERE source = ?1",
            params![old, new],
        )?;
        self.conn
            .execute("DELETE FROM collection_profiles WHERE source = ?1", [old])?;
        Ok(())
    }

    /// Records every source of an assignment, including already-curated pairs.
    /// The first record for a source and pair preserves how it was created.
    pub fn record_collection_assignment(
        &self,
        source: &str,
        folder: &str,
        track: TrackId,
        vibe: VibeId,
        added: bool,
    ) -> Result<bool, LibraryError> {
        Ok(self.conn.execute(
            "INSERT OR IGNORE INTO collection_assignments
             (source, folder, track_id, vibe_id, added) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![source, folder, track.0, vibe.0, added],
        )? > 0)
    }

    /// Recorded contributions let an unchanged import skip the backup and writes.
    pub fn collection_contributions(
        &self,
        source: &str,
    ) -> Result<CollectionContributions, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT folder, track_id, vibe_id FROM collection_assignments WHERE source = ?1",
        )?;
        let rows = stmt.query_map([source], |row| {
            Ok((row.get(0)?, TrackId(row.get(1)?), VibeId(row.get(2)?)))
        })?;
        let mut groups = CollectionContributions::new();
        for row in rows {
            let (group, track, vibe) = row?;
            groups.entry(group).or_default().insert((track, vibe));
        }
        Ok(groups)
    }

    /// The direct assignments for tracks under this source.
    pub fn collection_memberships(
        &self,
        source: &str,
    ) -> Result<HashMap<TrackId, BTreeSet<VibeId>>, LibraryError> {
        let prefix = source.trim_end_matches(std::path::is_separator);
        let mut stmt = self.conn.prepare(
            "SELECT tv.track_id, tv.vibe_id FROM track_vibes tv JOIN tracks t ON t.id = tv.track_id
             WHERE ?1 = '' OR (substr(t.path, 1, length(?1)) = ?1
             AND substr(t.path, length(?1) + 1, 1) IN ('/', ?2))",
        )?;
        let rows = stmt.query_map([prefix, std::path::MAIN_SEPARATOR_STR], |row| {
            Ok((TrackId(row.get(0)?), VibeId(row.get(1)?)))
        })?;
        let mut memberships = HashMap::<TrackId, BTreeSet<VibeId>>::new();
        for row in rows {
            let (track, vibe) = row?;
            memberships.entry(track).or_default().insert(vibe);
        }
        Ok(memberships)
    }

    /// Album evidence already indexed under this root.
    pub fn collection_album_tags(
        &self,
        source: &str,
    ) -> Result<HashMap<String, (String, String)>, LibraryError> {
        let prefix = source.trim_end_matches(std::path::is_separator);
        let mut stmt = self.conn.prepare(
            "SELECT path, album, coalesce(nullif(album_artist, ''), artist) FROM tracks
             WHERE album <> '' AND coalesce(nullif(album_artist, ''), artist) <> ''
             AND missing_since IS NULL AND (?1 = '' OR (substr(path, 1, length(?1)) = ?1
             AND substr(path, length(?1) + 1, 1) IN ('/', ?2)))",
        )?;
        let rows = stmt.query_map([prefix, std::path::MAIN_SEPARATOR_STR], |row| {
            Ok((row.get(0)?, (row.get(1)?, row.get(2)?)))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Explicit removals of imported pairs also apply to later import sources.
    pub fn collection_suppressed_pairs(&self) -> Result<Vec<(TrackId, VibeId)>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.track_id, t.vibe_id FROM track_vibe_tombstones t
             WHERE EXISTS (SELECT 1 FROM collection_assignments c
             WHERE c.track_id = t.track_id AND c.vibe_id = t.vibe_id)",
        )?;
        let rows = stmt.query_map([], |row| Ok((TrackId(row.get(0)?), VibeId(row.get(1)?))))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}
