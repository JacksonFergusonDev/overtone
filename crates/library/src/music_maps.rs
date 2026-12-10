//! Stored musical maps (`music_maps`), one per track.

use overtone_model::{TrackId, UnixMillis};
use rusqlite::{OptionalExtension, params};

use crate::{Library, LibraryError, now_millis};

/// A track's stored map. `data` is opaque here; overtone-core encodes and
/// decodes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMusicMap {
    pub algorithm: String,
    pub version: u32,
    pub os_build: String,
    /// The audio the map was computed from; `None` if the track had no
    /// audio hash yet.
    pub audio_hash: Option<String>,
    pub data: Vec<u8>,
    pub analyzed_at: UnixMillis,
}

impl Library {
    /// Stores or replaces `track`'s map. `analyzed_at` is set to now.
    pub fn save_music_map(&self, track: TrackId, map: &StoredMusicMap) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO music_maps (track_id, algorithm, version, os_build, audio_hash, data, \
             analyzed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (track_id) DO UPDATE \
             SET algorithm = excluded.algorithm, version = excluded.version, \
             os_build = excluded.os_build, audio_hash = excluded.audio_hash, \
             data = excluded.data, analyzed_at = excluded.analyzed_at",
            params![
                track.0,
                map.algorithm,
                map.version,
                map.os_build,
                map.audio_hash,
                map.data,
                now_millis()
            ],
        )?;
        Ok(())
    }

    /// `track`'s stored map, fresh or not.
    pub fn music_map(&self, track: TrackId) -> Result<Option<StoredMusicMap>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT algorithm, version, os_build, audio_hash, data, analyzed_at \
                 FROM music_maps WHERE track_id = ?1",
                [track.0],
                |row| {
                    Ok(StoredMusicMap {
                        algorithm: row.get(0)?,
                        version: row.get(1)?,
                        os_build: row.get(2)?,
                        audio_hash: row.get(3)?,
                        data: row.get(4)?,
                        analyzed_at: row.get(5)?,
                    })
                },
            )
            .optional()?)
    }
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
}
