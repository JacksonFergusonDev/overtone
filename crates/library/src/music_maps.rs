//! Stored musical maps (`music_maps`), one per track.

use std::collections::HashMap;

use overtone_model::{MusicSummary, TrackId, UnixMillis};
use rusqlite::{OptionalExtension, params};

use crate::{Library, LibraryError, now_millis};

/// A track's stored map. `data` is opaque here; overtone-core encodes and
/// decodes it.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredMusicMap {
    pub algorithm: String,
    pub version: u32,
    pub os_build: String,
    /// The audio the map was computed from; `None` if the track had no
    /// audio hash yet.
    pub audio_hash: Option<String>,
    /// Empty when the analysis ran and found no map.
    pub data: Vec<u8>,
    /// What the library shows from the map; `None` with no map.
    pub summary: Option<MusicSummary>,
    pub analyzed_at: UnixMillis,
}

/// The algorithm and derivation version a stored map must match to count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapVersion<'a> {
    pub algorithm: &'a str,
    pub version: u32,
}

impl Library {
    /// Stores or replaces `track`'s map. `analyzed_at` is set to now.
    pub fn save_music_map(&self, track: TrackId, map: &StoredMusicMap) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO music_maps (track_id, algorithm, version, os_build, audio_hash, data, \
             summary, analyzed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT (track_id) DO UPDATE \
             SET algorithm = excluded.algorithm, version = excluded.version, \
             os_build = excluded.os_build, audio_hash = excluded.audio_hash, \
             data = excluded.data, summary = excluded.summary, \
             analyzed_at = excluded.analyzed_at",
            params![
                track.0,
                map.algorithm,
                map.version,
                map.os_build,
                map.audio_hash,
                map.data,
                map.summary
                    .map(|s| serde_json::to_string(&s).unwrap_or_default()),
                now_millis()
            ],
        )?;
        // A new map hasn't been compared with Beat This! yet.
        self.conn.execute(
            "UPDATE analyzed_key_bpm SET grid_checked_version = NULL WHERE track_id = ?1",
            [track.0],
        )?;
        Ok(())
    }

    /// `track`'s stored map, fresh or not.
    pub fn music_map(&self, track: TrackId) -> Result<Option<StoredMusicMap>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT algorithm, version, os_build, audio_hash, data, summary, analyzed_at \
                 FROM music_maps WHERE track_id = ?1",
                [track.0],
                |row| {
                    Ok(StoredMusicMap {
                        algorithm: row.get(0)?,
                        version: row.get(1)?,
                        os_build: row.get(2)?,
                        audio_hash: row.get(3)?,
                        data: row.get(4)?,
                        summary: decode_summary(row.get(5)?),
                        analyzed_at: row.get(6)?,
                    })
                },
            )
            .optional()?)
    }

    /// When each track's map was made, for tracks whose map was made from
    /// the audio they have now and found something. Paired phones fetch a
    /// map when its time changes.
    pub fn music_map_times(&self) -> Result<HashMap<TrackId, UnixMillis>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT m.track_id, m.analyzed_at FROM music_maps m \
             JOIN tracks t ON t.id = m.track_id \
             WHERE length(m.data) > 0 \
               AND (m.audio_hash IS NULL OR m.audio_hash IS t.audio_hash)",
        )?;
        let rows = stmt.query_map([], |row| Ok((TrackId(row.get(0)?), row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Present tracks with no stored map from `version`, or one computed
    /// from audio that has since changed, in path order.
    pub fn tracks_needing_music_map(
        &self,
        version: MapVersion<'_>,
    ) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id FROM tracks t LEFT JOIN music_maps m ON m.track_id = t.id \
             WHERE t.missing_since IS NULL AND (m.track_id IS NULL OR m.algorithm != ?1 \
             OR m.version != ?2 OR m.audio_hash IS NOT t.audio_hash) \
             AND NOT EXISTS (SELECT 1 FROM companion_tracks c WHERE c.track_id = t.id) \
             ORDER BY t.path",
        )?;
        let ids = stmt
            .query_map(params![version.algorithm, version.version], |row| {
                Ok(TrackId(row.get(0)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Summaries of every current map from `version` whose audio hasn't
    /// changed since.
    pub fn music_summaries(
        &self,
        version: MapVersion<'_>,
    ) -> Result<Vec<(TrackId, MusicSummary)>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT m.track_id, m.summary FROM music_maps m JOIN tracks t ON t.id = m.track_id \
             WHERE m.summary IS NOT NULL AND m.algorithm = ?1 AND m.version = ?2 \
             AND m.audio_hash IS t.audio_hash",
        )?;
        let rows = stmt
            .query_map(params![version.algorithm, version.version], |row| {
                Ok((TrackId(row.get(0)?), row.get::<_, String>(1)?))
            })?
            .filter_map(|row| match row {
                Ok((id, text)) => decode_summary(Some(text)).map(|s| Ok((id, s))),
                Err(err) => Some(Err(err)),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

/// A stored summary, or `None` if there is none or it's from an older
/// shape (the map is then rebuilt when its version changes).
fn decode_summary(text: Option<String>) -> Option<MusicSummary> {
    text.and_then(|t| serde_json::from_str(&t).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracks::tests::scanned;

    fn stored(version: u32, data: &[u8]) -> StoredMusicMap {
        StoredMusicMap {
            algorithm: "apple-music-understanding".into(),
            version,
            os_build: "26B131".into(),
            audio_hash: Some("abc".into()),
            data: data.to_vec(),
            summary: None,
            analyzed_at: 0,
        }
    }

    #[test]
    fn saves_replaces_and_cascades_maps() {
        let mut lib = Library::open_in_memory().expect("open");
        let (id, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        assert_eq!(lib.music_map(id).expect("query"), None);
        lib.save_music_map(id, &stored(1, b"{}")).expect("save");
        lib.save_music_map(id, &stored(2, b"{\"a\":1}"))
            .expect("replace");
        let map = lib.music_map(id).expect("query").expect("stored");
        assert_eq!(
            (map.version, map.data.as_slice()),
            (2, b"{\"a\":1}".as_slice())
        );
        assert_eq!(map.audio_hash.as_deref(), Some("abc"));
        assert!(map.analyzed_at > 0);
        lib.forget_track(id).expect("forget");
        let count: i64 = lib
            .conn
            .query_row("SELECT COUNT(*) FROM music_maps", [], |row| row.get(0))
            .expect("count");
        assert_eq!(count, 0);
    }

    const CURRENT: MapVersion<'static> = MapVersion {
        algorithm: "apple-music-understanding",
        version: 2,
    };

    fn summary() -> MusicSummary {
        MusicSummary {
            bpm: Some(124.0),
            sections: 9,
            vocal_free_intro_bars: 16,
            vocal_free_outro_bars: 32,
            drumless_intro_bars: 0,
            drumless_outro_bars: 8,
            instrumental: false,
            variable_tempo: false,
        }
    }

    #[test]
    fn pending_tracks_and_summaries_follow_the_version_and_audio() {
        let lib = {
            let mut lib = Library::open_in_memory().expect("open");
            let (a, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("a");
            let (b, _) = lib.upsert_scanned(&scanned("/m/b.flac")).expect("b");
            let (c, _) = lib.upsert_scanned(&scanned("/m/c.flac")).expect("c");
            let hash = |id| lib.track(id).expect("track").audio_hash;
            // a: current, with a map. b: current, analyzed but no map.
            // c: an older version.
            let mut current = stored(2, b"{}");
            current.audio_hash = hash(a);
            current.summary = Some(summary());
            lib.save_music_map(a, &current).expect("a");
            let mut empty = stored(2, b"");
            empty.audio_hash = hash(b);
            lib.save_music_map(b, &empty).expect("b");
            let mut old = stored(1, b"{}");
            old.audio_hash = hash(c);
            old.summary = Some(summary());
            lib.save_music_map(c, &old).expect("c");
            assert_eq!(
                lib.tracks_needing_music_map(CURRENT).expect("pending"),
                vec![c]
            );
            assert_eq!(
                lib.music_summaries(CURRENT).expect("summaries"),
                vec![(a, summary())]
            );
            assert_eq!(
                lib.music_map(a).expect("map").and_then(|m| m.summary),
                Some(summary())
            );
            lib
        };
        // A changed file needs a new map and loses its summary.
        lib.conn
            .execute(
                "UPDATE tracks SET audio_hash = 'changed' WHERE path = '/m/a.flac'",
                [],
            )
            .expect("change");
        assert_eq!(
            lib.tracks_needing_music_map(CURRENT)
                .expect("pending")
                .len(),
            2
        );
        assert!(lib.music_summaries(CURRENT).expect("summaries").is_empty());
    }

    #[test]
    fn map_times_list_maps_that_found_something_for_the_current_audio() {
        let mut lib = Library::open_in_memory().expect("open");
        let (a, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("a");
        let (b, _) = lib.upsert_scanned(&scanned("/m/b.flac")).expect("b");
        let (c, _) = lib.upsert_scanned(&scanned("/m/c.flac")).expect("c");
        let hash = |lib: &Library, id| lib.track(id).expect("track").audio_hash;
        let mut found = stored(2, b"{}");
        found.audio_hash = hash(&lib, a);
        lib.save_music_map(a, &found).expect("a");
        let mut empty = stored(2, b"");
        empty.audio_hash = hash(&lib, b);
        lib.save_music_map(b, &empty).expect("b");
        let mut stale = stored(2, b"{}");
        stale.audio_hash = Some("other audio".into());
        lib.save_music_map(c, &stale).expect("c");
        let times = lib.music_map_times().expect("times");
        assert_eq!(times.keys().copied().collect::<Vec<_>>(), vec![a]);
        assert_eq!(
            times[&a],
            lib.music_map(a).expect("map").expect("stored").analyzed_at
        );
    }
}
