//! Writes a synthetic Serato history in both formats, for tests here and in
//! `overtone-core`. Every name in it is invented by the test that uses it.

use std::path::Path;

pub use rusqlite::Connection;
use rusqlite::params;

use super::{HISTORY_DIR, HistorySession};
use crate::codec::encode_utf16be;

/// The columns of Serato's own tables that matter, with its types.
const SCHEMA: &str = "
CREATE TABLE location (id INTEGER PRIMARY KEY, path TEXT);
CREATE TABLE history_session (
    id INTEGER PRIMARY KEY AUTOINCREMENT, start_time INTEGER NOT NULL,
    end_time INTEGER, name TEXT);
CREATE TABLE history_entry (
    id INTEGER PRIMARY KEY AUTOINCREMENT, location_id INTEGER,
    portable_id TEXT NOT NULL DEFAULT '', file_name TEXT, file_size INTEGER,
    artist TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT '',
    album TEXT NOT NULL DEFAULT '', genre TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL DEFAULT '', bpm REAL, length_ms INTEGER,
    session_id INTEGER NOT NULL DEFAULT -1, start_time INTEGER NOT NULL,
    end_time INTEGER DEFAULT -1, played INTEGER NOT NULL DEFAULT 0,
    deck TEXT NOT NULL DEFAULT '', device TEXT NOT NULL DEFAULT '');";

/// Serato's triggers call functions only its own app registers. Reading must
/// work with one in place; inserting can't.
const TRIGGER: &str = "
CREATE TRIGGER after_history_entry_insert AFTER INSERT ON history_entry
WHEN new.id < 0 BEGIN SELECT serato_str_norm(new.name); END;";

/// Creates a `master.sqlite` in WAL mode holding `sessions`.
pub fn write_database(path: &Path, sessions: &[HistorySession]) -> rusqlite::Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.execute_batch(SCHEMA)?;
    append_sessions(&mut conn, sessions)?;
    Ok(conn)
}

/// Adds `sessions` to an open fixture database in one transaction.
pub fn append_sessions(conn: &mut Connection, sessions: &[HistorySession]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch("DROP TRIGGER IF EXISTS after_history_entry_insert")?;
    for session in sessions {
        tx.execute(
            "INSERT INTO history_session (start_time, end_time, name) VALUES (?1, ?2, 'x')",
            params![session.started_at, session.ended_at],
        )?;
        let id = tx.last_insert_rowid();
        for entry in &session.entries {
            let portable = entry
                .stream_uri
                .clone()
                .or_else(|| {
                    entry
                        .path
                        .as_ref()
                        .map(|p| p.trim_start_matches('/').to_owned())
                })
                .unwrap_or_default();
            tx.execute(
                "INSERT INTO history_entry (portable_id, file_name, file_size, artist, name, \
                 album, genre, key, bpm, length_ms, session_id, start_time, end_time, played, \
                 deck, device) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, \
                 ?14, ?15, ?16)",
                params![
                    portable,
                    entry.file_name,
                    entry.file_size.unwrap_or(0),
                    entry.artist.as_deref().unwrap_or(""),
                    entry.title.as_deref().unwrap_or(""),
                    entry.album.as_deref().unwrap_or(""),
                    entry.genre.as_deref().unwrap_or(""),
                    entry.key.as_deref().unwrap_or(""),
                    entry.bpm.unwrap_or(0.0),
                    entry.duration_ms,
                    id,
                    entry.loaded_at,
                    entry.released_at.unwrap_or(-1),
                    i64::from(entry.marked_played),
                    entry.deck.map_or_default(|d| d.to_string()),
                    session.device.as_deref().unwrap_or(""),
                ],
            )?;
        }
    }
    tx.execute_batch(TRIGGER)?;
    tx.commit()
}

/// One TLV record.
pub fn record(tag: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = tag.to_vec();
    out.extend(
        u32::try_from(payload.len())
            .expect("small fixture")
            .to_be_bytes(),
    );
    out.extend_from_slice(payload);
    out
}

fn value(id: u32, payload: &[u8]) -> Vec<u8> {
    record(id.to_be_bytes(), payload)
}

fn number(id: u32, number: i64) -> Vec<u8> {
    value(
        id,
        &u32::try_from(number)
            .expect("fits a session file")
            .to_be_bytes(),
    )
}

fn text(id: u32, text: &str) -> Vec<u8> {
    value(id, &encode_utf16be(&format!("{text}\0")))
}

/// The bytes of one `oent` record.
pub fn entry_record(id: i64, entry: &super::HistoryEntry) -> Vec<u8> {
    let mut fields = number(1, id);
    let stream = entry
        .stream_uri
        .as_deref()
        .and_then(|uri| uri.rsplit('/').next())
        .and_then(|id| id.parse::<i64>().ok());
    if let Some(stream) = stream {
        fields.extend(text(2, &format!("/tmp/_{stream}.tdl")));
    } else if let Some(path) = &entry.path {
        fields.extend(text(2, path));
    }
    for (id, field) in [
        (6, &entry.title),
        (7, &entry.artist),
        (8, &entry.album),
        (9, &entry.genre),
        (51, &entry.key),
    ] {
        if let Some(field) = field {
            fields.extend(text(id, field));
        }
    }
    #[allow(clippy::cast_possible_truncation, reason = "a fixture's BPM")]
    fields.extend(number(15, entry.bpm.unwrap_or(0.0).round() as i64));
    fields.extend(number(28, entry.loaded_at));
    if let Some(released_at) = entry.released_at {
        fields.extend(number(29, released_at));
        fields.extend(number(45, released_at - entry.loaded_at));
    }
    fields.extend(number(31, entry.deck.unwrap_or(0)));
    fields.extend(value(50, &[u8::from(entry.marked_played)]));
    fields.extend(number(72, stream.unwrap_or(0)));
    // A field no reader knows.
    fields.extend(value(9000, &[1, 2, 3]));
    record(*b"oent", &record(*b"adat", &fields))
}

/// Writes `History/history.database` and one `.session` file per session.
pub fn write_session_files(serato_dir: &Path, sessions: &[HistorySession]) -> std::io::Result<()> {
    let dir = serato_dir.join(HISTORY_DIR);
    std::fs::create_dir_all(dir.join("Sessions"))?;
    let version = record(*b"vrsn", &encode_utf16be("1.0/Serato Scratch LIVE Review"));
    let mut list = version.clone();
    let mut entry_id = 1;
    for (at, session) in (1i64..).zip(sessions) {
        let mut fields = number(1, at);
        fields.extend(number(43, session.started_at));
        if let Some(ended_at) = session.ended_at {
            fields.extend(number(44, ended_at));
        }
        if let Some(offset) = session.utc_offset {
            fields.extend(value(59, &offset.to_be_bytes()));
        }
        if let Some(device) = &session.device {
            fields.extend(text(63, device));
        }
        list.extend(record(*b"oses", &record(*b"adat", &fields)));

        let mut file = version.clone();
        for entry in &session.entries {
            file.extend(entry_record(entry_id, entry));
            entry_id += 1;
        }
        std::fs::write(dir.join(format!("Sessions/{at}.session")), file)?;
    }
    std::fs::write(dir.join("history.database"), list)
}
