//! Play history in `_Serato_/History`, as Serato DJ 3 and earlier write it.
//!
//! `history.database` holds an `oses` record per session and
//! `Sessions/<id>.session` an `oent` record per load. Both wrap one `adat`
//! record of `[u32 field][u32 length][payload]` values. The field meanings
//! were checked against the same sessions after Serato DJ 4 imported them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{HistoryEntry, HistorySession, Times, clean, file_name_of, positive};
use crate::SeratoError;
use crate::codec::decode_utf16be;

/// The folder inside `_Serato_`.
pub const HISTORY_DIR: &str = "History";
const SESSION_LIST: &str = "history.database";
const SESSIONS_DIR: &str = "Sessions";
const SESSION_EXTENSION: &str = "session";

/// Field ids shared by both files, and those of `oent` records.
mod field {
    pub const ID: u32 = 1;
    pub const PATH: u32 = 2;
    pub const TITLE: u32 = 6;
    pub const ARTIST: u32 = 7;
    pub const ALBUM: u32 = 8;
    pub const GENRE: u32 = 9;
    pub const BPM: u32 = 15;
    pub const LOADED_AT: u32 = 28;
    pub const RELEASED_AT: u32 = 29;
    pub const DECK: u32 = 31;
    pub const PLAYED: u32 = 50;
    pub const KEY: u32 = 51;
    pub const DEVICE: u32 = 63;
    pub const STREAM_ID: u32 = 72;
    /// `oses` records.
    pub const SESSION_START: u32 = 43;
    pub const SESSION_END: u32 = 44;
    pub const UTC_OFFSET: u32 = 59;
}

/// The most hours any time zone is from UTC, with room to spare.
const MAX_OFFSET: i32 = 16 * 3600;

/// What the history folder held.
#[derive(Debug, Default)]
pub struct SessionFiles {
    /// Oldest first.
    pub sessions: Vec<HistorySession>,
    /// Files that couldn't be read in full, and why. Entries before the
    /// damage are kept.
    pub damaged: Vec<(PathBuf, String)>,
}

/// Reads `<serato_dir>/History`. Empty when there is none. A load whose time
/// can't be right, going by `now` in Unix seconds, is left out.
pub fn read_session_files(serato_dir: &Path, now: i64) -> Result<SessionFiles, SeratoError> {
    let history = serato_dir.join(HISTORY_DIR);
    let mut out = SessionFiles::default();
    let list_bytes;
    let mut listed = HashMap::new();
    let list = history.join(SESSION_LIST);
    if list.is_file() {
        list_bytes = std::fs::read(&list)?;
        let (records, damage) = adat_records(&list_bytes, *b"oses");
        for record in records {
            if let Some(id) = record.number(field::ID) {
                listed.insert(id, record);
            }
        }
        out.damaged
            .extend(damage.map(|reason| (list.clone(), reason)));
    }
    let dir = history.join(SESSIONS_DIR);
    if !dir.is_dir() {
        return Ok(out);
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(SESSION_EXTENSION))
        })
        .collect();
    files.sort();
    for path in files {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                out.damaged.push((path, err.to_string()));
                continue;
            }
        };
        let (records, damage) = adat_records(&bytes, *b"oent");
        let id = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.parse().ok());
        let mut times = Times::until(now);
        out.sessions.extend(session(
            &records,
            id.and_then(|id: i64| listed.get(&id)),
            &mut times,
        ));
        out.damaged
            .extend(damage.or(times.damage()).map(|reason| (path, reason)));
    }
    out.sessions.sort_by_key(|session| session.started_at);
    Ok(out)
}

fn session(
    records: &[Adat<'_>],
    listed: Option<&Adat<'_>>,
    times: &mut Times,
) -> Option<HistorySession> {
    // Serato can write an entry again as it changes. The last copy is
    // current; it keeps the first one's place.
    let mut order: Vec<i64> = Vec::new();
    let mut latest: HashMap<i64, &Adat<'_>> = HashMap::new();
    for (at, record) in records.iter().enumerate() {
        // An entry without an id can't be a repeat.
        let id = record
            .number(field::ID)
            .unwrap_or_else(|| -1 - i64::try_from(at).unwrap_or(i64::MAX - 1));
        if latest.insert(id, record).is_none() {
            order.push(id);
        }
    }
    let mut entries: Vec<HistoryEntry> = order
        .iter()
        .filter_map(|id| entry(latest.get(id)?, times))
        .collect();
    entries.sort_by_key(|entry| entry.loaded_at);
    let first = entries.first()?.loaded_at;
    Some(HistorySession {
        started_at: listed
            .and_then(|l| times.check(l.number(field::SESSION_START)))
            .unwrap_or(first),
        ended_at: listed
            .and_then(|l| times.check(l.number(field::SESSION_END)))
            .or_else(|| entries.iter().filter_map(|e| e.released_at).max()),
        utc_offset: listed
            .and_then(|l| l.signed(field::UTC_OFFSET))
            .filter(|offset| offset.abs() <= MAX_OFFSET),
        device: listed
            .and_then(|l| l.text(field::DEVICE))
            .or_else(|| records.iter().find_map(|r| r.text(field::DEVICE))),
        entries,
    })
}

fn entry(record: &Adat<'_>, times: &mut Times) -> Option<HistoryEntry> {
    let loaded_at = times.check(record.number(field::LOADED_AT))?;
    let stored = record.text(field::PATH);
    // A streamed track's path is a `_<id>.tdl` placeholder. Serato DJ 4
    // turned these into Tidal addresses, the only service seen in old files.
    let stream_uri = positive(record.number(field::STREAM_ID))
        .filter(|_| {
            stored.as_deref().is_none_or(|path| {
                Path::new(path)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("tdl"))
            })
        })
        .map(|id| format!("streaming://tidal/{id}"));
    let path = stored.filter(|_| stream_uri.is_none());
    Some(HistoryEntry {
        loaded_at,
        released_at: times
            .check(record.number(field::RELEASED_AT))
            .filter(|end| *end >= loaded_at),
        deck: positive(record.number(field::DECK)),
        marked_played: record.number(field::PLAYED) == Some(1),
        file_name: path.as_deref().and_then(file_name_of),
        path,
        stream_uri,
        title: record.text(field::TITLE),
        artist: record.text(field::ARTIST),
        album: record.text(field::ALBUM),
        genre: record.text(field::GENRE),
        bpm: positive(record.number(field::BPM))
            .and_then(|bpm| u16::try_from(bpm).ok())
            .map(f64::from),
        key: record.text(field::KEY),
        file_size: None,
        duration_ms: None,
    })
}

/// The values of one `adat` record.
struct Adat<'a>(HashMap<u32, &'a [u8]>);

impl Adat<'_> {
    fn number(&self, id: u32) -> Option<i64> {
        let bytes = *self.0.get(&id)?;
        match bytes.len() {
            1 => Some(i64::from(bytes[0])),
            4 => Some(i64::from(u32::from_be_bytes(bytes.try_into().ok()?))),
            8 => Some(i64::from_be_bytes(bytes.try_into().ok()?)),
            _ => None,
        }
    }

    fn signed(&self, id: u32) -> Option<i32> {
        let bytes: [u8; 4] = (*self.0.get(&id)?).try_into().ok()?;
        Some(i32::from_be_bytes(bytes))
    }

    /// Text that can't be decoded reads as missing.
    fn text(&self, id: u32) -> Option<String> {
        let text = decode_utf16be(self.0.get(&id)?).ok()?;
        clean(Some(text.trim_end_matches('\0').to_owned()))
    }
}

/// A record's tag and payload.
type Record<'a> = ([u8; 4], &'a [u8]);

/// `[4-byte tag][u32 length][payload]` records, with why reading stopped
/// early if it did. A file Serato is still writing can end mid-record.
fn records(bytes: &[u8]) -> (Vec<Record<'_>>, Option<String>) {
    let mut out = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let at = bytes.len() - rest.len();
        let Some((header, after)) = rest.split_first_chunk::<8>() else {
            return (out, Some(format!("it ends inside a record at byte {at}")));
        };
        let [t0, t1, t2, t3, n0, n1, n2, n3] = *header;
        let length = usize::try_from(u32::from_be_bytes([n0, n1, n2, n3])).unwrap_or(usize::MAX);
        let Some((payload, next)) = after.split_at_checked(length) else {
            return (out, Some(format!("it ends inside a record at byte {at}")));
        };
        out.push(([t0, t1, t2, t3], payload));
        rest = next;
    }
    (out, None)
}

/// The `adat` record inside each top-level `outer` record.
fn adat_records(bytes: &[u8], outer: [u8; 4]) -> (Vec<Adat<'_>>, Option<String>) {
    let (top, mut damage) = records(bytes);
    let mut out = Vec::new();
    for (_, payload) in top.into_iter().filter(|(tag, _)| *tag == outer) {
        let (inner, inner_damage) = records(payload);
        for (_, values) in inner.into_iter().filter(|(tag, _)| tag == b"adat") {
            let (fields, field_damage) = records(values);
            damage = damage.or(field_damage);
            out.push(Adat(
                fields
                    .into_iter()
                    .map(|(tag, value)| (u32::from_be_bytes(tag), value))
                    .collect(),
            ));
        }
        damage = damage.or(inner_damage);
    }
    (out, damage)
}
