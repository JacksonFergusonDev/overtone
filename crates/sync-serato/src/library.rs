//! Read-only access to the key and BPM in Serato's own library.
//!
//! Serato DJ 4 keeps its library in `~/Library/Application
//! Support/Serato/Library/master.sqlite`: an `asset` row per track with
//! `bpm` and `key`, and a `location` row per volume. The boot volume's
//! location has an empty `path`, and its assets' `portable_id` is the
//! absolute path without the leading slash. Streaming assets have a
//! `streaming://` portable ID and are skipped.
//!
//! Older versions keep `database V2` in each `_Serato_` folder: the same
//! TLV records as a `.crate`, one `otrk` per track holding `pfil` (the
//! path relative to the volume, no leading slash), `tbpm`, and `tkey` as
//! UTF-16BE text. Serato 4 still writes it as a legacy mirror.
//!
//! Nothing here writes. Open `master.sqlite` only from a copy: SQLite can
//! create `-wal` and `-shm` files beside any database it opens.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::SeratoError;
use crate::codec::{CrateFile, Record, Tag};
use crate::paths::absolute_path_for;

/// Serato 4's library database, relative to the home folder.
pub const MASTER_SQLITE_RELATIVE: &str = "Library/Application Support/Serato/Library/master.sqlite";

/// The track list inside each `_Serato_` folder.
pub const DATABASE_V2: &str = "database V2";

const TAG_FILE: Tag = *b"pfil";
const TAG_BPM: Tag = *b"tbpm";
const TAG_KEY: Tag = *b"tkey";

/// One track's key and BPM in Serato's library.
#[derive(Debug, Clone, PartialEq)]
pub struct SeratoKeyBpm {
    /// Absolute path of the file.
    pub path: PathBuf,
    pub bpm: Option<f64>,
    /// The key as Serato shows it, such as `Fm`.
    pub key: Option<String>,
}

fn parse_bpm(text: &str) -> Option<f64> {
    let bpm: f64 = text.trim().replace(',', ".").parse().ok()?;
    (bpm.is_finite() && bpm > 0.0 && bpm < 1000.0).then_some(bpm)
}

fn clean(text: Option<String>) -> Option<String> {
    text.map(|t| {
        t.trim_matches(|c: char| c == '\0' || c.is_whitespace())
            .to_string()
    })
    .filter(|t| !t.is_empty())
}

/// Reads a `database V2` file from `serato_dir`, resolving paths against
/// it. Records whose text can't be decoded are skipped.
pub fn read_database_v2(
    bytes: &[u8],
    serato_dir: &Path,
    home: &Path,
) -> Result<Vec<SeratoKeyBpm>, SeratoError> {
    let file = CrateFile::parse(bytes)?;
    let text = |record: &Record, tag: Tag| record.child(tag).and_then(|r| r.as_text().ok());
    Ok(file
        .track_records()
        .filter_map(|record| {
            let pfil = text(record, TAG_FILE).filter(|p| !p.is_empty())?;
            let bpm = text(record, TAG_BPM).as_deref().and_then(parse_bpm);
            let key = clean(text(record, TAG_KEY));
            Some(SeratoKeyBpm {
                path: absolute_path_for(serato_dir, &pfil, home),
                bpm,
                key,
            })
        })
        .collect())
}

/// Reads key and BPM from a copy of Serato 4's `master.sqlite`.
pub fn read_master_sqlite(path: &Path) -> Result<Vec<SeratoKeyBpm>, SeratoError> {
    let invalid =
        |err: rusqlite::Error| SeratoError::InvalidFormat(format!("{}: {err}", path.display()));
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags).map_err(invalid)?;
    let mut stmt = conn
        .prepare(
            "SELECT l.path, a.portable_id, a.bpm, a.key FROM asset AS a \
             JOIN location AS l ON l.id = a.location_id \
             WHERE a.type = 'audio' AND a.portable_id <> '' \
             AND instr(a.portable_id, '://') = 0",
        )
        .map_err(invalid)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<f64>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(invalid)?;
    let mut out = Vec::new();
    for row in rows {
        let (volume, portable_id, bpm, key) = row.map_err(invalid)?;
        let relative = portable_id.trim_start_matches('/');
        let path = match volume.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            Some(volume) => Path::new(volume).join(relative),
            None => Path::new("/").join(relative),
        };
        out.push(SeratoKeyBpm {
            path,
            bpm: bpm.filter(|b| b.is_finite() && *b > 0.0),
            key: clean(key),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Record, TAG_TRACK, TAG_VERSION};

    #[test]
    fn reads_database_v2_tracks() {
        let mut file = CrateFile { records: vec![] };
        file.records.push(Record::text(
            TAG_VERSION,
            "2.0/Serato Scratch LIVE Database",
        ));
        file.records.push(Record::container(
            TAG_TRACK,
            vec![
                Record::text(*b"ttyp", "mp3"),
                Record::text(TAG_FILE, "Users/dj/Music/a.mp3"),
                Record::text(TAG_BPM, "128.00"),
                Record::text(TAG_KEY, "Fm"),
            ],
        ));
        file.records.push(Record::container(
            TAG_TRACK,
            vec![
                Record::text(TAG_FILE, "Music/b.flac"),
                Record::text(TAG_KEY, ""),
            ],
        ));
        file.records.push(Record::container(TAG_TRACK, vec![]));
        let bytes = file.to_bytes().expect("bytes");

        let home = Path::new("/Users/dj");
        let tracks =
            read_database_v2(&bytes, &home.join("Music/_Serato_"), home).expect("read boot");
        assert_eq!(
            tracks,
            [
                SeratoKeyBpm {
                    path: "/Users/dj/Music/a.mp3".into(),
                    bpm: Some(128.0),
                    key: Some("Fm".into()),
                },
                SeratoKeyBpm {
                    path: "/Music/b.flac".into(),
                    bpm: None,
                    key: None,
                },
            ]
        );
        let tracks = read_database_v2(&bytes, Path::new("/Volumes/USB/_Serato_"), home)
            .expect("read external");
        assert_eq!(tracks[1].path, Path::new("/Volumes/USB/Music/b.flac"));
    }

    #[test]
    fn reads_master_sqlite_assets() {
        let dir = tempfile::TempDir::new().expect("dir");
        let path = dir.path().join("master.sqlite");
        let conn = Connection::open(&path).expect("create");
        conn.execute_batch(
            "CREATE TABLE location (id INTEGER PRIMARY KEY, path TEXT);
             CREATE TABLE asset (id INTEGER PRIMARY KEY, location_id INTEGER NOT NULL,
                portable_id TEXT NOT NULL DEFAULT '', type TEXT NOT NULL DEFAULT '',
                key TEXT NOT NULL DEFAULT '', bpm REAL);
             INSERT INTO location VALUES (2, ''), (4, ''), (6, '/Volumes/USB');
             INSERT INTO asset VALUES
                (1, 2, 'Users/dj/Music/a.mp3', 'audio', 'Fm', 128.0),
                (2, 2, 'Users/dj/Music/b.mp3', 'audio', '', NULL),
                (3, 4, 'streaming://apple_music/1', 'audio', 'Am', 120.0),
                (4, 2, 'Users/dj/Music/clip.mp4', 'video', 'Am', 120.0),
                (5, 6, 'Music/c.flac', 'audio', '12m', 174.0);",
        )
        .expect("fill");
        drop(conn);
        let tracks = read_master_sqlite(&path).expect("read");
        assert_eq!(
            tracks,
            [
                SeratoKeyBpm {
                    path: "/Users/dj/Music/a.mp3".into(),
                    bpm: Some(128.0),
                    key: Some("Fm".into()),
                },
                SeratoKeyBpm {
                    path: "/Users/dj/Music/b.mp3".into(),
                    bpm: None,
                    key: None,
                },
                SeratoKeyBpm {
                    path: "/Volumes/USB/Music/c.flac".into(),
                    bpm: Some(174.0),
                    key: Some("12m".into()),
                },
            ]
        );
    }
}
