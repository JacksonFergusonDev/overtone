//! Play history in Serato DJ 4's `master.sqlite`.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};

use super::{HistoryEntry, HistorySession, Times, clean, file_name_of, positive};
use crate::SeratoError;

/// Without these a table isn't one this reader knows.
const REQUIRED: [&str; 4] = ["session_id", "portable_id", "start_time", "end_time"];

fn open(path: &Path) -> rusqlite::Result<Connection> {
    // Read-write so SQLite can replay the copy's own `-wal`.
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

fn columns(conn: &Connection, table: &str) -> rusqlite::Result<HashSet<String>> {
    conn.prepare("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |row| row.get(0))?
        .collect()
}

/// Whether this copy of `master.sqlite` has play history tables. Early
/// Serato DJ 4 libraries may not.
pub fn has_history(path: &Path) -> Result<bool, SeratoError> {
    let read = || -> rusqlite::Result<bool> {
        let conn = open(path)?;
        let entries = columns(&conn, "history_entry")?;
        let sessions = columns(&conn, "history_session")?;
        Ok(REQUIRED.iter().all(|c| entries.contains(*c)) && sessions.contains("start_time"))
    };
    read().map_err(|err| invalid(path, &err))
}

fn invalid(path: &Path, err: &rusqlite::Error) -> SeratoError {
    SeratoError::InvalidFormat(format!("{}: {err}", path.display()))
}

/// Whether the history tables in this copy are intact. A copy taken while
/// Serato was writing might not be.
pub fn history_is_intact(path: &Path) -> bool {
    // The whole database can't be checked: other tables sort by a collation
    // only Serato has.
    let check = |table: &str| -> rusqlite::Result<bool> {
        let result: String =
            open(path)?.query_row(&format!("PRAGMA quick_check({table})"), [], |row| {
                row.get(0)
            })?;
        Ok(result == "ok")
    };
    ["history_session", "history_entry"]
        .into_iter()
        .all(|table| check(table).unwrap_or(false))
}

/// Reads every session from a copy of `master.sqlite`, oldest first. Never
/// pass the live file: SQLite can create files beside any database it opens.
///
/// Columns this Serato version lacks read as empty. Nothing here needs
/// Serato's own collations or functions, which only its triggers use.
///
/// A load whose time can't be right, going by `now` in Unix seconds, is left
/// out. The second value says so.
pub fn read_history_database(
    path: &Path,
    now: i64,
) -> Result<(Vec<HistorySession>, Option<String>), SeratoError> {
    let mut times = Times::until(now);
    let sessions = read(path, &mut times).map_err(|err| invalid(path, &err))?;
    Ok((sessions, times.damage()))
}

/// A stored time. What isn't a number becomes one no time can be.
fn time(value: Option<Value>) -> Option<i64> {
    value.map(|value| number(value).unwrap_or(i64::MAX))
}

fn read(path: &Path, times: &mut Times) -> rusqlite::Result<Vec<HistorySession>> {
    let conn = open(path)?;
    let mut sessions: Vec<(i64, HistorySession)> = conn
        .prepare("SELECT id, start_time, end_time FROM history_session ORDER BY start_time, id")?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                HistorySession {
                    started_at: times.check(time(row.get(1)?)).unwrap_or(0),
                    ended_at: times.check(time(row.get(2)?)),
                    ..HistorySession::default()
                },
            ))
        })?
        .collect::<Result<_, _>>()?;
    let index: HashMap<i64, usize> = sessions
        .iter()
        .enumerate()
        .map(|(at, (id, _))| (*id, at))
        .collect();

    let has = columns(&conn, "history_entry")?;
    let column = |name: &str| {
        if has.contains(name) {
            format!("e.{name}")
        } else {
            "NULL".to_owned()
        }
    };
    let volume = if has.contains("location_id") && columns(&conn, "location")?.contains("path") {
        "(SELECT l.path FROM location AS l WHERE l.id = e.location_id)"
    } else {
        "NULL"
    };
    let sql = format!(
        "SELECT e.session_id, e.start_time, e.end_time, e.portable_id, {volume}, {} \
         FROM history_entry AS e ORDER BY e.start_time, e.id",
        [
            "deck",
            "played",
            "file_name",
            "name",
            "artist",
            "album",
            "genre",
            "bpm",
            "key",
            "file_size",
            "length_ms",
            "device",
        ]
        .map(column)
        .join(", ")
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let Some((_, session)) = index.get(&row.get(0)?).and_then(|at| sessions.get_mut(*at))
        else {
            continue;
        };
        let Some(loaded_at) = times.check(time(row.get(1)?)) else {
            continue;
        };
        let portable: String = row.get(3)?;
        let mount: Option<String> = row.get(4)?;
        let streamed = portable.contains("://");
        let path = (!streamed && !portable.is_empty()).then(|| {
            let relative = portable.trim_start_matches('/');
            match clean(mount) {
                Some(mount) => format!("{}/{relative}", mount.trim_end_matches('/')),
                None => format!("/{relative}"),
            }
        });
        if session.device.is_none() {
            session.device = clean(row.get(16)?);
        }
        session.entries.push(HistoryEntry {
            loaded_at,
            released_at: times
                .check(time(row.get(2)?))
                .filter(|end| *end >= loaded_at),
            // Text in Serato's schema, but a number in every row seen.
            deck: row
                .get::<_, Option<Value>>(5)?
                .and_then(number)
                .filter(|deck| *deck > 0),
            marked_played: row.get::<_, Option<i64>>(6)? == Some(1),
            file_name: clean(row.get(7)?).or_else(|| path.as_deref().and_then(file_name_of)),
            path,
            stream_uri: streamed.then_some(portable),
            title: clean(row.get(8)?),
            artist: clean(row.get(9)?),
            album: clean(row.get(10)?),
            genre: clean(row.get(11)?),
            bpm: row
                .get::<_, Option<f64>>(12)?
                .filter(|bpm| bpm.is_finite() && *bpm > 0.0),
            key: clean(row.get(13)?),
            file_size: positive(row.get(14)?),
            duration_ms: positive(row.get(15)?),
        });
    }
    Ok(sessions
        .into_iter()
        .filter_map(|(_, mut session)| {
            if session.started_at == 0 {
                session.started_at = session.entries.first()?.loaded_at;
            }
            Some(session)
        })
        .collect())
}

fn number(value: Value) -> Option<i64> {
    match value {
        Value::Integer(n) => Some(n),
        Value::Text(text) => text.trim().parse().ok(),
        _ => None,
    }
}
