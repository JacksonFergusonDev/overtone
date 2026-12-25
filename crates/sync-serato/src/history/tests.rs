use std::path::PathBuf;

use tempfile::TempDir;

use super::fixture::{entry_record, record, write_database, write_session_files};
use super::*;

const NIGHT: i64 = 1_700_000_000;
const NOW: i64 = NIGHT + 30 * 86_400;

fn entry(at: i64, seconds: i64, deck: i64, name: &str) -> HistoryEntry {
    HistoryEntry {
        loaded_at: NIGHT + at,
        released_at: Some(NIGHT + at + seconds),
        deck: Some(deck),
        marked_played: true,
        path: Some(format!("/Users/dj/Music/{name}.mp3")),
        file_name: Some(format!("{name}.mp3")),
        title: Some(name.to_owned()),
        artist: Some("Artist".to_owned()),
        bpm: Some(128.0),
        key: Some("Am".to_owned()),
        ..HistoryEntry::default()
    }
}

fn night() -> HistorySession {
    let mut streamed = entry(300, 200, 2, "Streamed");
    streamed.path = None;
    streamed.file_name = None;
    streamed.stream_uri = Some("streaming://tidal/123".to_owned());
    let mut open = entry(500, 0, 1, "Still loaded \u{e9}");
    open.released_at = None;
    open.marked_played = false;
    HistorySession {
        started_at: NIGHT,
        ended_at: Some(NIGHT + 900),
        utc_offset: Some(-25_200),
        device: Some("Controller".to_owned()),
        entries: vec![entry(0, 300, 1, "One"), streamed, open],
    }
}

fn session_file(dir: &TempDir) -> PathBuf {
    dir.path().join("History/Sessions/1.session")
}

#[test]
fn both_readers_agree_except_for_the_offset_only_files_have() {
    let dir = TempDir::new().expect("dir");
    let expected = night();
    write_session_files(dir.path(), std::slice::from_ref(&expected)).expect("files");
    let files = read_session_files(dir.path(), NOW).expect("read");
    assert!(files.damaged.is_empty(), "{:?}", files.damaged);
    assert_eq!(files.sessions, std::slice::from_ref(&expected));

    let path = dir.path().join("master.sqlite");
    drop(write_database(&path, std::slice::from_ref(&expected)).expect("database"));
    assert!(has_history(&path).expect("history"));
    assert!(history_is_intact(&path));
    let (from_database, damage) = read_history_database(&path, NOW).expect("read");
    assert_eq!(damage, None);
    assert_eq!(
        from_database,
        [HistorySession {
            utc_offset: None,
            ..expected
        }]
    );
}

#[test]
fn a_repeated_entry_counts_once_with_its_last_values() {
    let dir = TempDir::new().expect("dir");
    write_session_files(dir.path(), &[night()]).expect("files");
    let mut open = entry(0, 0, 1, "One");
    open.released_at = None;
    open.marked_played = false;
    let bytes = [
        entry_record(7, &open),
        entry_record(8, &entry(60, 100, 2, "Two")),
        entry_record(7, &entry(0, 300, 1, "One")),
    ]
    .concat();
    std::fs::write(session_file(&dir), bytes).expect("write");
    let files = read_session_files(dir.path(), NOW).expect("read");
    let entries = &files.sessions[0].entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].released_at, Some(NIGHT + 300));
    assert!(entries[0].marked_played);
}

#[test]
fn a_file_cut_short_keeps_what_came_before() {
    let dir = TempDir::new().expect("dir");
    write_session_files(dir.path(), &[night()]).expect("files");
    let path = session_file(&dir);
    let whole = std::fs::read(&path).expect("read");
    for cut in [whole.len() - 1, whole.len() - 40] {
        std::fs::write(&path, &whole[..cut]).expect("write");
        let files = read_session_files(dir.path(), NOW).expect("read");
        assert_eq!(files.damaged.len(), 1);
        assert_eq!(files.sessions[0].entries.len(), 2);
    }
    // Every cut is survivable, whatever is left.
    for cut in 0..whole.len() {
        std::fs::write(&path, &whole[..cut]).expect("write");
        read_session_files(dir.path(), NOW).expect("read");
    }
}

#[test]
fn a_session_the_list_does_not_name_starts_at_its_first_load() {
    let dir = TempDir::new().expect("dir");
    write_session_files(dir.path(), &[night()]).expect("files");
    std::fs::remove_file(dir.path().join("History/history.database")).expect("remove");
    let files = read_session_files(dir.path(), NOW).expect("read");
    let session = &files.sessions[0];
    assert_eq!(session.started_at, NIGHT);
    assert_eq!(session.ended_at, Some(NIGHT + 500));
    assert_eq!(
        (session.utc_offset, session.device.as_deref()),
        (None, None)
    );
}

#[test]
fn odd_text_and_strange_sizes_read_as_missing() {
    let dir = TempDir::new().expect("dir");
    write_session_files(dir.path(), &[night()]).expect("files");
    let value = |id: u32, bytes: &[u8]| record(id.to_be_bytes(), bytes);
    let at = u32::try_from(NIGHT).expect("fits").to_be_bytes();
    let fields = [
        value(6, &[0, 0x41, 0]),
        value(28, &at),
        value(29, &[1, 2]),
        value(31, &[0, 0, 0, 0]),
    ]
    .concat();
    let no_time = record(*b"oent", &record(*b"adat", &value(6, &[0, 0x41])));
    let bytes = [
        record(*b"oent", &record(*b"adat", &fields)),
        no_time,
        record(*b"zzzz", &[1]),
    ]
    .concat();
    std::fs::write(session_file(&dir), bytes).expect("write");
    let files = read_session_files(dir.path(), NOW).expect("read");
    assert_eq!(
        files.sessions[0].entries,
        [HistoryEntry {
            loaded_at: NIGHT,
            ..HistoryEntry::default()
        }]
    );
}

#[test]
fn nothing_there_is_not_an_error() {
    let dir = TempDir::new().expect("dir");
    assert!(
        read_session_files(dir.path(), NOW)
            .expect("read")
            .sessions
            .is_empty()
    );
    let path = dir.path().join("other.sqlite");
    rusqlite::Connection::open(&path)
        .expect("open")
        .execute_batch("CREATE TABLE asset (id INTEGER)")
        .expect("table");
    assert!(!has_history(&path).expect("read"));
    std::fs::write(&path, b"not a database at all, only some text").expect("write");
    assert!(!history_is_intact(&path));
    assert!(has_history(&path).is_err());
}

#[test]
fn reads_leading_slashes_drives_and_missing_columns() {
    let dir = TempDir::new().expect("dir");
    let path = dir.path().join("master.sqlite");
    rusqlite::Connection::open(&path)
        .expect("open")
        .execute_batch(
            "CREATE TABLE location (id INTEGER PRIMARY KEY, path TEXT);
             INSERT INTO location VALUES (1, '/Volumes/USB/'), (2, NULL);
             CREATE TABLE history_session (id INTEGER, start_time INTEGER, end_time INTEGER);
             INSERT INTO history_session VALUES (1, 1700000100, 0);
             CREATE TABLE history_entry (id INTEGER PRIMARY KEY, session_id INTEGER,
                 location_id INTEGER, portable_id TEXT, start_time INTEGER, end_time INTEGER,
                 played INTEGER);
             INSERT INTO history_entry VALUES
                 (1, 1, NULL, '/Users/dj/a.mp3', 1700000100, 1700000200, 1),
                 (2, 1, 2, 'Users/dj/b.mp3', 1700000200, 1700000150, 0),
                 (3, 1, 1, 'Music/c.mp3', 1700000300, -1, 1),
                 (4, 99, 1, 'orphan.mp3', 1700000300, -1, 1);",
        )
        .expect("tables");
    let (sessions, damage) = read_history_database(&path, NOW).expect("read");
    assert_eq!(damage, None);
    let entries = &sessions[0].entries;
    let paths: Vec<_> = entries.iter().filter_map(|e| e.path.as_deref()).collect();
    assert_eq!(
        paths,
        [
            "/Users/dj/a.mp3",
            "/Users/dj/b.mp3",
            "/Volumes/USB/Music/c.mp3"
        ]
    );
    assert_eq!(entries[0].file_name.as_deref(), Some("a.mp3"));
    assert_eq!(entries[1].released_at, None, "a release before the load");
    assert_eq!((sessions[0].ended_at, entries[2].released_at), (None, None));
}

#[test]
fn impossible_times_are_left_out_and_reported_by_both_readers() {
    let dir = TempDir::new().expect("dir");
    let path = dir.path().join("master.sqlite");
    let bad = |at: i64, name: &str| HistoryEntry {
        loaded_at: at,
        released_at: None,
        ..entry(0, 0, 1, name)
    };
    let mut night = night();
    // Year 9999, one that overflows as milliseconds, 1999, and over a day
    // from now. A bad release only loses the release.
    night.entries.extend([
        bad(253_370_764_800, "far"),
        bad(i64::MAX / 2, "overflow"),
        bad(946_684_799, "old"),
        bad(NOW + 86_401, "soon"),
        HistoryEntry {
            released_at: Some(253_370_764_800),
            ..entry(700, 0, 2, "late release")
        },
        bad(NOW + 86_400, "just possible"),
    ]);
    let conn = write_database(&path, std::slice::from_ref(&night)).expect("database");
    let (sessions, damage) = read_history_database(&path, NOW).expect("read");
    let titles = |sessions: &[HistorySession]| -> Vec<String> {
        sessions[0]
            .entries
            .iter()
            .skip(3)
            .filter_map(|e| e.title.clone())
            .collect()
    };
    assert_eq!(titles(&sessions), ["late release", "just possible"]);
    assert_eq!(sessions[0].entries[3].released_at, None);
    assert_eq!(damage.as_deref(), Some("5 times in it can't be right"));

    // A session whose own time is damaged starts at its first load, and one
    // that isn't a number is no different.
    conn.execute("UPDATE history_session SET start_time = 'soon'", [])
        .expect("update");
    let (sessions, _) = read_history_database(&path, NOW).expect("read");
    assert_eq!(sessions[0].started_at, NIGHT);

    write_session_files(dir.path(), &[self::night()]).expect("files");
    let value = |id: u32, bytes: &[u8]| record(id.to_be_bytes(), bytes);
    let far = value(28, &(i64::MAX / 2).to_be_bytes());
    let mut bytes = std::fs::read(session_file(&dir)).expect("read");
    bytes.extend(record(*b"oent", &record(*b"adat", &far)));
    std::fs::write(session_file(&dir), bytes).expect("write");
    let files = read_session_files(dir.path(), NOW).expect("read");
    assert_eq!(files.sessions, [self::night()]);
    assert_eq!(files.damaged.len(), 1);
    assert_eq!(files.damaged[0].1, "1 time in it can't be right");
}
