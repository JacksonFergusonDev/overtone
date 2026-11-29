//! Key and BPM imported from DJ apps' libraries.
//!
//! Each import replaces every row of one source, so a track the DJ app no
//! longer knows loses its value from that app. Rows go with their track.

use std::collections::HashMap;

use overtone_model::{KeyBpmReading, KeyBpmSource, TrackId};
use rusqlite::params;

use crate::{Library, LibraryError, now_millis};

/// One track's key and BPM as a DJ app's library has them.
#[derive(Debug, Clone, PartialEq)]
pub struct DjKeyBpm {
    pub track_id: TrackId,
    pub bpm: Option<f64>,
    pub key: Option<String>,
}

fn reading(source: &str, bpm: Option<f64>, key: Option<String>) -> Option<KeyBpmReading> {
    Some(KeyBpmReading {
        source: KeyBpmSource::parse(source)?,
        bpm,
        key,
    })
}

impl Library {
    /// Replaces everything stored from `source` with `rows`. Rows without
    /// a BPM or key are skipped. Returns how many rows were stored.
    pub fn replace_dj_key_bpm(
        &mut self,
        source: KeyBpmSource,
        rows: &[DjKeyBpm],
    ) -> Result<usize, LibraryError> {
        let now = now_millis();
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM dj_key_bpm WHERE source = ?1",
            [source.as_str()],
        )?;
        let mut stored = 0;
        {
            let mut insert = tx.prepare(
                "INSERT OR REPLACE INTO dj_key_bpm (track_id, source, bpm, musical_key, imported_at) \
                 SELECT ?1, ?2, ?3, ?4, ?5 WHERE EXISTS (SELECT 1 FROM tracks WHERE id = ?1)",
            )?;
            for row in rows {
                let bpm = row.bpm.filter(|b| b.is_finite() && *b > 0.0);
                let key = row.key.as_deref().map(str::trim).filter(|k| !k.is_empty());
                if bpm.is_none() && key.is_none() {
                    continue;
                }
                stored +=
                    insert.execute(params![row.track_id.0, source.as_str(), bpm, key, now])?;
            }
        }
        tx.commit()?;
        Ok(stored)
    }

    pub(crate) fn dj_key_bpm_for(
        &self,
        track: TrackId,
    ) -> Result<Vec<KeyBpmReading>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT source, bpm, musical_key FROM dj_key_bpm WHERE track_id = ?1 ORDER BY source",
        )?;
        let rows = stmt
            .query_map([track.0], |row| {
                Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(source, bpm, key)| reading(&source, bpm, key))
            .collect())
    }

    pub(crate) fn all_dj_key_bpm(
        &self,
    ) -> Result<HashMap<TrackId, Vec<KeyBpmReading>>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id, source, bpm, musical_key FROM dj_key_bpm")?;
        let mut out: HashMap<TrackId, Vec<KeyBpmReading>> = HashMap::new();
        for row in stmt.query_map([], |row| {
            Ok((
                TrackId(row.get(0)?),
                row.get::<_, String>(1)?,
                row.get(2)?,
                row.get(3)?,
            ))
        })? {
            let (track, source, bpm, key) = row?;
            if let Some(reading) = reading(&source, bpm, key) {
                out.entry(track).or_default().push(reading);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use overtone_model::{EmbeddedKeyBpm, TrackTags};

    use super::*;
    use crate::tracks::tests::scanned;

    #[test]
    fn imports_replace_one_source_and_resolve_with_the_tags() {
        let mut library = Library::open_in_memory().expect("open");
        let mut a = scanned("/m/a.flac");
        a.tags = TrackTags {
            bpm: None,
            key: None,
            ..a.tags
        };
        a.embedded = EmbeddedKeyBpm {
            key: Some("3A".into()),
            key_source: Some(KeyBpmSource::MixedInKey),
            ..EmbeddedKeyBpm::default()
        };
        let (a, _) = library.upsert_scanned(&a).expect("upsert a");
        let (b, _) = library
            .upsert_scanned(&scanned("/m/b.flac"))
            .expect("upsert b");

        let stored = library
            .replace_dj_key_bpm(
                KeyBpmSource::Serato,
                &[
                    DjKeyBpm {
                        track_id: a,
                        bpm: Some(128.0),
                        key: Some("Bbm".into()),
                    },
                    DjKeyBpm {
                        track_id: b,
                        bpm: None,
                        key: None,
                    },
                    DjKeyBpm {
                        track_id: TrackId(999),
                        bpm: Some(1.0),
                        key: None,
                    },
                ],
            )
            .expect("import");
        assert_eq!(stored, 1, "empty rows and unknown tracks are skipped");

        let track = library.track(a).expect("track");
        assert_eq!(track.key_bpm.bpm, Some(128.0));
        assert_eq!(track.key_bpm.bpm_source, Some(KeyBpmSource::Serato));
        assert_eq!(track.key_bpm.key_source, Some(KeyBpmSource::MixedInKey));
        assert!(!track.key_bpm.key_disagrees, "3A is B flat minor");
        let all = library.tracks().expect("tracks");
        assert_eq!(
            all.iter().find(|t| t.id == a).map(|t| &t.key_bpm),
            Some(&track.key_bpm)
        );

        library
            .replace_dj_key_bpm(KeyBpmSource::Serato, &[])
            .expect("empty import");
        let track = library.track(a).expect("track");
        assert_eq!(track.key_bpm.bpm, None);
        assert_eq!(track.key_bpm.key_source, Some(KeyBpmSource::MixedInKey));
    }
}
