//! Key and BPM imported from DJ apps' libraries, and from Overtone's own
//! analysis.
//!
//! Each import replaces every row of one source, so a track the DJ app no
//! longer knows loses its value from that app. Analyzed values live in
//! their own table with the algorithm, version, and audio hash behind
//! them. Rows go with their track.

use std::collections::{HashMap, HashSet};

use overtone_model::{GridReview, KeyBpmReading, KeyBpmSource, TrackId};
use rusqlite::{OptionalExtension, params};

use crate::{Library, LibraryError, MapVersion, now_millis};

/// One track's key and BPM as a DJ app's library has them.
#[derive(Debug, Clone, PartialEq)]
pub struct DjKeyBpm {
    pub track_id: TrackId,
    pub bpm: Option<f64>,
    pub key: Option<String>,
}

fn analyzed_reading(bpm: Option<f64>, key: Option<String>) -> Option<KeyBpmReading> {
    (bpm.is_some() || key.is_some()).then_some(KeyBpmReading {
        source: KeyBpmSource::Analysis,
        bpm,
        key,
    })
}

fn reading(source: &str, bpm: Option<f64>, key: Option<String>) -> Option<KeyBpmReading> {
    Some(KeyBpmReading {
        source: KeyBpmSource::parse(source)?,
        bpm,
        key,
    })
}

/// What Overtone's own analysis found for one track's key or BPM.
#[derive(Debug, Clone, PartialEq)]
pub struct Analyzed<T> {
    pub track_id: TrackId,
    /// `None` when the analysis ran and found nothing, such as silence.
    pub value: Option<T>,
    /// Hash of the audio that was analyzed, which a rescan may have replaced
    /// since.
    pub audio_hash: Option<String>,
}

/// The algorithm and version an analyzed value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Analyzer<'a> {
    pub algorithm: &'a str,
    pub version: u32,
}

impl Library {
    /// Stores analyzed keys (spelled as `MusicalKey::name` writes them),
    /// replacing each track's previous analyzed key. Unknown tracks are
    /// skipped. Returns how many were stored.
    pub fn save_analyzed_keys(
        &mut self,
        analyzer: Analyzer<'_>,
        rows: &[Analyzed<String>],
    ) -> Result<usize, LibraryError> {
        self.save_analyzed("musical_key", "key", analyzer, rows)
    }

    /// Stores analyzed BPMs, replacing each track's previous analyzed BPM.
    pub fn save_analyzed_bpms(
        &mut self,
        analyzer: Analyzer<'_>,
        rows: &[Analyzed<f64>],
    ) -> Result<usize, LibraryError> {
        let rows: Vec<Analyzed<f64>> = rows
            .iter()
            .map(|row| Analyzed {
                track_id: row.track_id,
                value: row.value.filter(|b| b.is_finite() && *b > 0.0),
                audio_hash: row.audio_hash.clone(),
            })
            .collect();
        self.save_analyzed("bpm", "bpm", analyzer, &rows)
    }

    fn save_analyzed<T: rusqlite::ToSql>(
        &mut self,
        value_column: &str,
        prefix: &str,
        analyzer: Analyzer<'_>,
        rows: &[Analyzed<T>],
    ) -> Result<usize, LibraryError> {
        let now = now_millis();
        let tx = self.conn.transaction()?;
        let mut stored = 0;
        {
            let mut upsert = tx.prepare(&format!(
                "INSERT INTO analyzed_key_bpm (track_id, {value_column}, {prefix}_algorithm, \
                 {prefix}_version, {prefix}_audio_hash, {prefix}_analyzed_at) \
                 SELECT id, ?2, ?3, ?4, ?5, ?6 FROM tracks WHERE id = ?1 \
                 ON CONFLICT (track_id) DO UPDATE SET {value_column} = excluded.{value_column}, \
                 {prefix}_algorithm = excluded.{prefix}_algorithm, \
                 {prefix}_version = excluded.{prefix}_version, \
                 {prefix}_audio_hash = excluded.{prefix}_audio_hash, \
                 {prefix}_analyzed_at = excluded.{prefix}_analyzed_at"
            ))?;
            for row in rows {
                stored += upsert.execute(params![
                    row.track_id.0,
                    row.value,
                    analyzer.algorithm,
                    analyzer.version,
                    row.audio_hash,
                    now
                ])?;
            }
        }
        tx.commit()?;
        Ok(stored)
    }

    /// Present tracks with no analyzed key from `analyzer`, one from an
    /// older version, or one computed from audio that has since changed.
    pub fn tracks_needing_key_analysis(
        &self,
        analyzer: Analyzer<'_>,
    ) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id FROM tracks t LEFT JOIN analyzed_key_bpm a ON a.track_id = t.id \
             WHERE t.missing_since IS NULL AND (a.key_algorithm IS NULL \
             OR a.key_algorithm != ?1 OR a.key_version < ?2 \
             OR a.key_audio_hash IS NOT t.audio_hash) \
             AND NOT EXISTS (SELECT 1 FROM companion_tracks c WHERE c.track_id = t.id) \
             ORDER BY t.path",
        )?;
        let ids = stmt
            .query_map(params![analyzer.algorithm, analyzer.version], |row| {
                Ok(TrackId(row.get(0)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Records whether `track`'s beat grids need a person's check, for the
    /// audio it has now. `None` clears the flag.
    pub fn save_grid_review(
        &mut self,
        track: TrackId,
        review: Option<GridReview>,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO analyzed_key_bpm (track_id, bpm_review, bpm_review_audio_hash) \
             SELECT id, ?2, audio_hash FROM tracks WHERE id = ?1 \
             ON CONFLICT (track_id) DO UPDATE SET bpm_review = excluded.bpm_review, \
             bpm_review_audio_hash = excluded.bpm_review_audio_hash",
            params![track.0, review.map(GridReview::as_str)],
        )?;
        Ok(())
    }

    /// Records that `track`'s grids were compared under `rules_version`, for
    /// the audio it has now.
    pub fn save_grid_check(
        &mut self,
        track: TrackId,
        rules_version: u32,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO analyzed_key_bpm (track_id, grid_checked_version, \
             grid_checked_audio_hash) SELECT id, ?2, audio_hash FROM tracks WHERE id = ?1 \
             ON CONFLICT (track_id) DO UPDATE SET \
             grid_checked_version = excluded.grid_checked_version, \
             grid_checked_audio_hash = excluded.grid_checked_audio_hash",
            params![track.0, rules_version],
        )?;
        Ok(())
    }

    /// Present tracks with a current track map from `map_version` whose grids
    /// haven't been compared under `rules_version` for the audio they have
    /// now, in path order.
    pub fn tracks_needing_grid_check(
        &self,
        map_version: MapVersion<'_>,
        rules_version: u32,
    ) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id FROM tracks t JOIN music_maps m ON m.track_id = t.id \
             LEFT JOIN analyzed_key_bpm a ON a.track_id = t.id \
             WHERE t.missing_since IS NULL AND m.algorithm = ?1 AND m.version = ?2 \
             AND m.audio_hash IS t.audio_hash AND m.summary IS NOT NULL \
             AND (a.grid_checked_version IS NOT ?3 \
             OR a.grid_checked_audio_hash IS NOT t.audio_hash) ORDER BY t.path",
        )?;
        let ids = stmt
            .query_map(
                params![map_version.algorithm, map_version.version, rules_version],
                |row| Ok(TrackId(row.get(0)?)),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// `track`'s grid review flag, if it was set for the audio it has now.
    pub(crate) fn grid_review_for(
        &self,
        track: TrackId,
    ) -> Result<Option<GridReview>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT a.bpm_review FROM analyzed_key_bpm a JOIN tracks t ON t.id = a.track_id \
                 WHERE a.track_id = ?1 AND a.bpm_review IS NOT NULL \
                 AND a.bpm_review_audio_hash IS t.audio_hash",
                [track.0],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .and_then(|text| GridReview::parse(&text)))
    }

    /// Every flagged track's reason, for audio that hasn't changed since.
    pub(crate) fn all_grid_reviews(&self) -> Result<HashMap<TrackId, GridReview>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT a.track_id, a.bpm_review FROM analyzed_key_bpm a \
             JOIN tracks t ON t.id = a.track_id WHERE a.bpm_review IS NOT NULL \
             AND a.bpm_review_audio_hash IS t.audio_hash",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((TrackId(row.get(0)?), row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, text)| GridReview::parse(&text).map(|r| (id, r)))
            .collect())
    }

    pub(crate) fn analyzed_key_bpm_for(
        &self,
        track: TrackId,
    ) -> Result<Option<KeyBpmReading>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT bpm, musical_key FROM analyzed_key_bpm WHERE track_id = ?1",
                [track.0],
                |row| Ok(analyzed_reading(row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .flatten())
    }

    pub(crate) fn all_analyzed_key_bpm(
        &self,
    ) -> Result<HashMap<TrackId, KeyBpmReading>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id, bpm, musical_key FROM analyzed_key_bpm")?;
        let mut out = HashMap::new();
        for row in stmt.query_map([], |row| {
            Ok((TrackId(row.get(0)?), row.get(1)?, row.get(2)?))
        })? {
            let (track, bpm, key) = row?;
            if let Some(reading) = analyzed_reading(bpm, key) {
                out.insert(track, reading);
            }
        }
        Ok(out)
    }

    /// Replaces everything stored from `source` with `rows`. Rows without
    /// a BPM or key are skipped. Returns how many rows were stored.
    pub fn replace_dj_key_bpm(
        &mut self,
        source: KeyBpmSource,
        rows: &[DjKeyBpm],
    ) -> Result<usize, LibraryError> {
        self.replace_dj_key_bpm_except(source, rows, &HashSet::new())
    }

    /// [`Self::replace_dj_key_bpm`], but the tracks in `keep` hold on to what
    /// is stored for them unless `rows` has something newer. For an import
    /// that couldn't read everything `source` covers.
    pub fn replace_dj_key_bpm_except(
        &mut self,
        source: KeyBpmSource,
        rows: &[DjKeyBpm],
        keep: &HashSet<TrackId>,
    ) -> Result<usize, LibraryError> {
        let now = now_millis();
        let tx = self.conn.transaction()?;
        {
            let stored = tx
                .prepare("SELECT track_id FROM dj_key_bpm WHERE source = ?1")?
                .query_map([source.as_str()], |row| Ok(TrackId(row.get(0)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut delete =
                tx.prepare("DELETE FROM dj_key_bpm WHERE track_id = ?1 AND source = ?2")?;
            for track in stored.iter().filter(|track| !keep.contains(track)) {
                delete.execute(params![track.0, source.as_str()])?;
            }
        }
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

    /// Replaces every imported reading for one track with `readings`, whatever
    /// their source. A paired phone uses this to show the key and BPM its
    /// desktop resolved, since it has no DJ apps or analysis of its own.
    pub fn replace_track_key_bpm(
        &self,
        track: TrackId,
        readings: &[KeyBpmReading],
    ) -> Result<(), LibraryError> {
        let now = now_millis();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM dj_key_bpm WHERE track_id = ?1", [track.0])?;
        for reading in readings {
            tx.execute(
                "INSERT OR REPLACE INTO dj_key_bpm \
                 (track_id, source, bpm, musical_key, imported_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    track.0,
                    reading.source.as_str(),
                    reading.bpm,
                    reading.key,
                    now
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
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

    const KEYFINDER: Analyzer<'static> = Analyzer {
        algorithm: "libkeyfinder",
        version: 1,
    };

    #[test]
    fn grid_review_flags_follow_the_audio_and_can_be_cleared() {
        let mut library = Library::open_in_memory().expect("open");
        let mut a = scanned("/m/a.flac");
        a.audio_hash = Some("hash-1".into());
        let (a, _) = library.upsert_scanned(&a).expect("upsert");
        let (b, _) = library
            .upsert_scanned(&scanned("/m/b.flac"))
            .expect("upsert b");
        assert_eq!(library.track(a).expect("track").key_bpm.bpm_review, None);

        library
            .save_grid_review(a, Some(GridReview::BeatsDisagree))
            .expect("flag");
        let flagged = |library: &Library| {
            let one = library.track(a).expect("track").key_bpm.bpm_review;
            let all = library
                .tracks()
                .expect("tracks")
                .into_iter()
                .find(|t| t.id == a)
                .expect("a")
                .key_bpm
                .bpm_review;
            assert_eq!(one, all);
            one
        };
        assert_eq!(flagged(&library), Some(GridReview::BeatsDisagree));
        assert_eq!(library.track(b).expect("b").key_bpm.bpm_review, None);
        // A flag alone adds no BPM reading.
        let readings = library.track(a).expect("track").key_bpm.readings;
        assert!(readings.iter().all(|r| r.source != KeyBpmSource::Analysis));

        // The flag belongs to the audio it was computed from.
        let mut changed = scanned("/m/a.flac");
        changed.audio_hash = Some("hash-2".into());
        changed.file_size += 1;
        library.upsert_scanned(&changed).expect("upsert changed");
        assert_eq!(flagged(&library), None);

        library
            .save_grid_review(a, Some(GridReview::TempoVaries))
            .expect("flag again");
        assert_eq!(flagged(&library), Some(GridReview::TempoVaries));
        library.save_grid_review(a, None).expect("clear");
        assert_eq!(flagged(&library), None);
    }

    #[test]
    fn analyzed_values_fill_in_last_and_never_override() {
        let mut library = Library::open_in_memory().expect("open");
        // a has tags (174 BPM, 8A); b has none.
        let (a, _) = library
            .upsert_scanned(&scanned("/m/a.flac"))
            .expect("upsert a");
        let mut b = scanned("/m/b.flac");
        b.tags = TrackTags::default();
        let (b, _) = library.upsert_scanned(&b).expect("upsert b");
        assert_eq!(
            library
                .tracks_needing_key_analysis(KEYFINDER)
                .expect("pending"),
            [a, b]
        );

        let stored = library
            .save_analyzed_keys(
                KEYFINDER,
                &[
                    Analyzed {
                        track_id: a,
                        value: Some("Bbm".into()),
                        audio_hash: Some("hash-/m/a.flac".into()),
                    },
                    Analyzed {
                        track_id: b,
                        value: Some("Am".into()),
                        audio_hash: Some("hash-/m/b.flac".into()),
                    },
                    Analyzed {
                        track_id: TrackId(999),
                        value: Some("C".into()),
                        audio_hash: None,
                    },
                ],
            )
            .expect("save keys");
        assert_eq!(stored, 2, "unknown tracks are skipped");
        library
            .save_analyzed_bpms(
                Analyzer {
                    algorithm: "beat-this",
                    version: 1,
                },
                &[Analyzed {
                    track_id: b,
                    value: Some(128.0),
                    audio_hash: Some("hash-/m/b.flac".into()),
                }],
            )
            .expect("save bpm");

        let track_a = library.track(a).expect("a");
        assert_eq!(track_a.key_bpm.key_source, Some(KeyBpmSource::File));
        assert_eq!(
            track_a
                .key_bpm
                .key
                .as_ref()
                .and_then(|k| k.camelot.as_deref()),
            Some("8A")
        );
        assert!(
            !track_a.key_bpm.key_disagrees,
            "the analysis doesn't raise the flag"
        );
        assert!(
            track_a
                .key_bpm
                .readings
                .iter()
                .any(|r| r.source == KeyBpmSource::Analysis)
        );
        // The tag columns are untouched.
        assert_eq!(track_a.tags.key.as_deref(), Some("8A"));

        let track_b = library.track(b).expect("b");
        assert_eq!(track_b.key_bpm.key_source, Some(KeyBpmSource::Analysis));
        assert_eq!(track_b.key_bpm.bpm_source, Some(KeyBpmSource::Analysis));
        assert_eq!(track_b.key_bpm.bpm, Some(128.0));
        assert_eq!(track_b.tags.key, None);
        let all = library.tracks().expect("tracks");
        assert_eq!(
            all.iter().find(|t| t.id == b).map(|t| &t.key_bpm),
            Some(&track_b.key_bpm)
        );

        // A DJ app's value for b takes over from the analysis.
        library
            .replace_dj_key_bpm(
                KeyBpmSource::Rekordbox,
                &[DjKeyBpm {
                    track_id: b,
                    bpm: Some(127.9),
                    key: Some("9A".into()),
                }],
            )
            .expect("import");
        let track_b = library.track(b).expect("b");
        assert_eq!(track_b.key_bpm.key_source, Some(KeyBpmSource::Rekordbox));
        assert_eq!(track_b.key_bpm.bpm_source, Some(KeyBpmSource::Rekordbox));
        assert!(!track_b.key_bpm.key_disagrees);
        assert!(!track_b.key_bpm.bpm_disagrees);
    }

    #[test]
    fn key_analysis_reruns_for_new_versions_and_changed_audio() {
        let mut library = Library::open_in_memory().expect("open");
        let (a, _) = library
            .upsert_scanned(&scanned("/m/a.flac"))
            .expect("upsert a");
        library
            .save_analyzed_keys(
                KEYFINDER,
                &[Analyzed {
                    track_id: a,
                    value: None,
                    audio_hash: Some("hash-/m/a.flac".into()),
                }],
            )
            .expect("save silence");
        assert!(
            library
                .tracks_needing_key_analysis(KEYFINDER)
                .expect("pending")
                .is_empty(),
            "silence counts as analyzed"
        );
        assert_eq!(library.track(a).expect("a").key_bpm.readings.len(), 1);
        let newer = Analyzer {
            version: 2,
            ..KEYFINDER
        };
        assert_eq!(
            library.tracks_needing_key_analysis(newer).expect("pending"),
            [a]
        );

        let mut changed = scanned("/m/a.flac");
        changed.file_size += 1;
        changed.audio_hash = Some("other audio".into());
        library.upsert_scanned(&changed).expect("scan again");
        assert_eq!(
            library
                .tracks_needing_key_analysis(KEYFINDER)
                .expect("pending"),
            [a]
        );
    }

    #[test]
    fn a_key_analyzed_before_the_file_was_replaced_is_stale() {
        let mut lib = Library::open_in_memory().expect("open");
        let analyzer = Analyzer {
            algorithm: "test",
            version: 1,
        };
        let file = |size, hash: &str| crate::ScannedTrack {
            path: "/m/a.flac".into(),
            file_size: size,
            audio_hash: Some(hash.into()),
            ..crate::ScannedTrack::default()
        };
        let (id, _) = lib.upsert_scanned(&file(1, "old")).expect("insert");
        // The file is replaced and scanned while its old audio is analyzed.
        lib.upsert_scanned(&file(2, "new")).expect("replace");
        let row = Analyzed {
            track_id: id,
            value: Some("Am".to_owned()),
            audio_hash: Some("old".to_owned()),
        };
        lib.save_analyzed_keys(analyzer, &[row]).expect("save");
        assert_eq!(
            lib.tracks_needing_key_analysis(analyzer).expect("pending"),
            [id]
        );
    }
}
