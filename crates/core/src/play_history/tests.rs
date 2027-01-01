use std::path::{Path, PathBuf};
use std::sync::mpsc;

use overtone_library::{NewEntry, NewSession, ScannedTrack};
use overtone_model::{
    AudioProperties, DjApp, QualityReport, QualityVerdict, ReviewStatus, TrackId, TrackTags,
};
use overtone_sync_serato::history::fixture::{
    Connection, append_sessions, write_database, write_session_files,
};
use overtone_sync_serato::history::{HistoryEntry, HistorySession};
use tempfile::TempDir;

use super::*;

/// 2024-01-05 20:00 UTC, a Friday.
const START: i64 = 1_704_484_800;
const DAY: i64 = 86_400;
/// Ten years later, in milliseconds.
const NOW: i64 = (START + 3650 * DAY) * 1000;

fn load(at: i64, seconds: i64, deck: i64, name: &str) -> HistoryEntry {
    HistoryEntry {
        loaded_at: at,
        released_at: Some(at + seconds),
        deck: Some(deck),
        marked_played: true,
        path: Some(format!("/Users/dj/Old/{name}.mp3")),
        file_name: Some(format!("{name}.mp3")),
        title: Some(name.to_owned()),
        artist: Some(format!("{}. Artist", &name[..1])),
        bpm: Some(128.0),
        key: Some("8A".to_owned()),
        ..HistoryEntry::default()
    }
}

/// A night of `names`, one every three minutes on alternating decks.
fn night(start: i64, names: &[&str]) -> HistorySession {
    let entries: Vec<HistoryEntry> = (0..)
        .zip(names)
        .map(|(at, name)| load(start + at * 180, 300, at % 2 + 1, name))
        .collect();
    HistorySession {
        started_at: start,
        ended_at: entries.last().and_then(|e| e.released_at),
        entries,
        ..HistorySession::default()
    }
}

struct Serato {
    dir: TempDir,
    sources: HistorySources,
}

fn serato(sessions: &[HistorySession]) -> Serato {
    let dir = TempDir::new().expect("dir");
    let master = dir.path().join("master.sqlite");
    drop(write_database(&master, sessions).expect("database"));
    Serato {
        sources: HistorySources {
            serato_master: Some(master),
            serato_dirs: vec![],
        },
        dir,
    }
}

fn imported(sessions: &[HistorySession]) -> Library {
    let library = Library::open_in_memory().expect("open");
    import(&library, &serato(sessions).sources, NOW + 1).expect("import");
    library
}

fn history(library: &Library) -> History {
    History::load(library, TimeZone::UTC).expect("load")
}

fn report(library: &Library, query: &HistoryQuery) -> PlayHistoryReport {
    history(library).report(library, query).expect("report")
}

fn all(library: &Library) -> PlayHistoryReport {
    report(library, &HistoryQuery::default())
}

fn track(library: &mut Library, path: &str, title: &str, size: u64) -> TrackId {
    library
        .upsert_scanned(&ScannedTrack {
            path: path.to_owned(),
            file_size: size,
            modified_at: 1,
            properties: AudioProperties {
                duration_ms: Some(180_000),
                ..AudioProperties::default()
            },
            tags: TrackTags {
                title: Some(title.to_owned()),
                artist: Some(format!("{}. Artist", &title[..1])),
                bpm: Some(128.0),
                year: Some(2015),
                ..TrackTags::default()
            },
            ..ScannedTrack::default()
        })
        .expect("upsert")
        .0
}

fn listing(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out: Vec<_> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| (e.path().to_owned(), std::fs::read(e.path()).expect("read")))
        .collect();
    out.sort();
    out
}

// Importing

#[test]
fn importing_leaves_serato_untouched_and_a_second_import_changes_nothing() {
    let first = night(START, &["a", "b", "c"]);
    let serato = serato(&[]);
    let master = serato.sources.serato_master.clone().expect("master");
    // A connection left open keeps its rows in the -wal, as Serato's does.
    let mut open = connect(&master);
    append_sessions(&mut open, &[first]).expect("append");
    let before = listing(serato.dir.path());
    assert!(
        before
            .iter()
            .any(|(path, bytes)| { path.to_string_lossy().ends_with("-wal") && !bytes.is_empty() })
    );

    let library = Library::open_in_memory().expect("open");
    let done = import(&library, &serato.sources, NOW + 1).expect("import");
    assert_eq!((done.sessions_added, done.entries_added), (1, 3));
    assert_eq!(listing(serato.dir.path()), before);

    let again = import(&library, &serato.sources, NOW + 2).expect("import");
    assert!(!again.changed());
    let refreshed = refresh(&library, &serato.sources, NOW + 3).expect("refresh");
    assert_eq!(refreshed.sources[0].status, HistoryImportStatus::Unchanged);

    append_sessions(&mut open, &[night(START + DAY, &["d"])]).expect("append");
    let refreshed = refresh(&library, &serato.sources, NOW + 4).expect("refresh");
    assert_eq!((refreshed.sessions_added, refreshed.entries_added), (1, 1));
}

fn connect(path: &Path) -> Connection {
    Connection::open(path).expect("open")
}

#[test]
fn a_refresh_never_reads_a_place_the_dj_has_not_imported_from() {
    let serato = serato(&[night(START, &["a"])]);
    let library = Library::open_in_memory().expect("open");
    let done = refresh(&library, &serato.sources, NOW + 1).expect("refresh");
    assert!(done.sources.is_empty());
    assert_eq!(all(&library).record.entries, 0);
}

#[test]
fn copies_a_database_another_writer_keeps_changing() {
    let serato = serato(&[]);
    let master = serato.sources.serato_master.clone().expect("master");
    let (stop, stopped) = mpsc::channel::<()>();
    let (started, wait) = mpsc::channel();
    let writer = std::thread::spawn({
        let master = master.clone();
        move || {
            let mut conn = connect(&master);
            let mut written = 0;
            // Paced, so the copies compete with it but the file stays small.
            let pace = std::time::Duration::from_millis(5);
            while matches!(
                stopped.recv_timeout(pace),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                // Two entries in one transaction: a copy must have both or
                // neither.
                append_sessions(&mut conn, &[night(START + written * DAY, &["a", "b"])])
                    .expect("append");
                written += 1;
                let _ = started.send(());
            }
        }
    });
    wait.recv().expect("the writer runs");
    let mut copies = 0;
    for at in 1..=8 {
        let library = Library::open_in_memory().expect("open");
        let done = import(&library, &serato.sources, NOW + at).expect("import");
        // Serato's busiest moment can still win every try. That is an error
        // to report, never half a history.
        if done.sources[0].status == HistoryImportStatus::Imported {
            copies += 1;
            assert!(done.sessions_added > 0);
            assert_eq!(done.entries_added, done.sessions_added * 2);
        } else {
            assert_eq!(done.sources[0].status, HistoryImportStatus::Failed);
            assert_eq!(done.entries_added, 0);
        }
    }
    stop.send(()).expect("stop");
    writer.join().expect("writer");
    assert!(copies > 0, "no copy succeeded");
}

#[test]
fn the_older_files_add_the_offset_and_a_broken_place_loses_nothing() {
    let mut older = night(START, &["a", "b"]);
    older.utc_offset = Some(-5 * 3600);
    older.device = Some("Controller".to_owned());
    let mut newer = older.clone();
    newer.utc_offset = None;
    newer.device = None;
    let mut serato = serato(&[newer, night(START + DAY, &["c"])]);
    let folder = serato.dir.path().join("_Serato_");
    write_session_files(&folder, &[older, night(START - DAY, &["z"])]).expect("files");
    serato.sources.serato_dirs = vec![folder, serato.dir.path().join("nothing here")];

    let library = Library::open_in_memory().expect("open");
    let done = import(&library, &serato.sources, NOW + 1).expect("import");
    assert_eq!((done.sessions_added, done.entries_added), (3, 4));
    assert_eq!(done.sources[2].status, HistoryImportStatus::NotFound);
    let log = history(&library)
        .log(&HistoryQuery::default())
        .expect("log");
    let b = log
        .iter()
        .find(|row| row.title.as_deref() == Some("b"))
        .expect("b");
    // 20:03 UTC, five hours behind.
    assert_eq!(
        (b.date.as_str(), b.time.as_str()),
        ("2024-01-05", "15:03:00")
    );
    assert_eq!(b.device.as_deref(), Some("Controller"));

    let master = serato.sources.serato_master.clone().expect("master");
    std::fs::write(&master, b"nonsense").expect("write");
    let done = import(&library, &serato.sources, NOW + 2).expect("import");
    assert_eq!(done.sources[0].status, HistoryImportStatus::Failed);
    assert!(done.sources[0].message.is_some());
    assert_eq!(all(&library).record.entries, 4);
}

#[test]
fn a_damaged_time_is_reported_and_the_rest_still_counts() {
    let mut broken = night(START, &["a", "b", "c"]);
    // Too large for milliseconds, and the year 9999.
    broken.entries[1].loaded_at = i64::MAX / 4;
    broken.entries[2].loaded_at = 253_370_764_800;
    let serato = serato(&[broken]);
    let library = Library::open_in_memory().expect("open");
    let done = import(&library, &serato.sources, NOW).expect("import");
    let source = &done.sources[0];
    assert_eq!(source.status, HistoryImportStatus::Imported);
    let message = source.message.clone().expect("a message");
    assert!(message.contains("master.sqlite"), "{message}");
    let found = all(&library);
    assert_eq!((found.totals.plays, found.months.len()), (1, 1));
    // It's still known the next time, when nothing has changed.
    assert_eq!(found.record.sources[0].problem.as_ref(), Some(&message));
    let again = refresh(&library, &serato.sources, NOW).expect("refresh");
    assert_eq!(again.sources[0].status, HistoryImportStatus::Unchanged);
    assert_eq!(again.sources[0].message, Some(message));
}

#[test]
fn a_wrong_date_already_stored_does_not_fill_centuries_of_months() {
    // The readers refuse such a time. This one is in the library already.
    let library = imported(&[night(START, &["a"])]);
    let year_9999 = 253_370_764_800_000;
    let session = overtone_library::NewSession {
        source_key: "far".to_owned(),
        started_at: year_9999,
        entries: vec![overtone_library::NewEntry {
            loaded_at: year_9999,
            released_at: Some(year_9999 + 200_000),
            marked_played: Some(true),
            title: Some("far".to_owned()),
            ..overtone_library::NewEntry::default()
        }],
        ..overtone_library::NewSession::default()
    };
    library
        .import_play_history(DjApp::Serato, &[], NOW, &[session])
        .expect("import");
    let found = all(&library);
    assert_eq!((found.totals.plays, found.months.len()), (2, 2));
}

#[test]
fn a_drive_from_another_computer_keeps_its_own_session() {
    // Both began in the same second and loaded the same deck.
    let mut serato = serato(&[night(START, &["a", "b"])]);
    let folder = serato.dir.path().join("_Serato_");
    write_session_files(&folder, &[night(START, &["x", "y", "z"])]).expect("files");
    serato.sources.serato_dirs = vec![folder];
    let library = Library::open_in_memory().expect("open");
    let done = import(&library, &serato.sources, NOW).expect("import");
    assert_eq!((done.sessions_added, done.entries_added), (2, 5));
    assert!(
        !import(&library, &serato.sources, NOW)
            .expect("import")
            .changed()
    );
    assert_eq!(all(&library).totals.tracks, 5);
}

// Matching

#[test]
fn matches_by_the_strongest_evidence_and_refuses_to_guess() {
    let mut library = Library::open_in_memory().expect("open");
    let by_path = track(&mut library, "/Users/dj/Old/path.mp3", "path", 1);
    let moved = track(&mut library, "/Users/dj/New/moved.mp3", "moved", 1);
    let converted = track(&mut library, "/Users/dj/New/conv.flac", "conv", 1);
    let renamed = track(&mut library, "/Users/dj/New/01 other name.mp3", "tags", 1);
    track(&mut library, "/Users/dj/New/twin.mp3", "twin", 1);
    let twin = track(&mut library, "/Users/dj/New/b/twin.mp3", "twin", 77);
    track(
        &mut library,
        "/Users/dj/New/reused.mp3",
        "Something else",
        1,
    );

    // The same artist and title, but another BPM and key: another version.
    track(&mut library, "/Users/dj/New/02 mix.mp3", "version", 1);
    let mut version = load(START - 180, 300, 2, "version");
    version.bpm = Some(90.0);
    let mut reused = load(START, 300, 1, "reused");
    reused.bpm = Some(90.0);
    let mut sized = load(START + 180, 300, 2, "twin");
    sized.file_size = Some(77);
    let mut streamed = load(START + 360, 300, 1, "moved");
    streamed.path = None;
    streamed.file_name = None;
    streamed.stream_uri = Some("streaming://tidal/5".to_owned());
    // A compatible duration and half-time tempo can corroborate a filename.
    let mut half = load(START + 540, 300, 2, "moved");
    half.title = None;
    half.artist = None;
    half.duration_ms = Some(180_000);
    half.bpm = Some(64.0);
    let mut session = night(START + 720, &["path", "conv", "tags", "twin"]);
    let mut conflicting = load(START + 1_440, 300, 2, "moved");
    conflicting.title = Some("moved (edit)".to_owned());
    session.entries.push(conflicting);
    session
        .entries
        .splice(0..0, [version, reused, sized, streamed, half]);
    session.started_at = START;
    import(&library, &serato(&[session]).sources, NOW + 1).expect("import");

    let mut found: Vec<_> = history(&library)
        .log(&HistoryQuery::default())
        .expect("log")
        .into_iter()
        .map(|row| (row.method, row.track_id))
        .collect();
    found.reverse();
    assert_eq!(
        found,
        [
            (MatchMethod::InsufficientEvidence, None),
            (MatchMethod::InsufficientEvidence, None),
            (MatchMethod::FileName, Some(twin)),
            (MatchMethod::Streaming, None),
            (MatchMethod::FileName, Some(moved)),
            (MatchMethod::Path, Some(by_path)),
            (MatchMethod::Stem, Some(converted)),
            (MatchMethod::ArtistTitle, Some(renamed)),
            (MatchMethod::Ambiguous, None),
            (MatchMethod::InsufficientEvidence, None),
        ]
    );
}

#[test]
fn reconciles_moved_and_normalized_files_without_guessing_between_edits() {
    let mut session = night(
        START,
        &["moved", "punctuation", "conversion", "shared", "absent"],
    );
    session.entries[0].path = Some(r"E:\Collection\House\Deep\moved.mp3".to_owned());
    session.entries[1].file_name = Some("Take-off.mp3".to_owned());
    session.entries[1].title = Some("Take-off".to_owned());
    session.entries[1].artist = Some("T Artist".to_owned());
    session.entries[1].duration_ms = Some(179_500);
    session.entries[2].duration_ms = Some(180_500);
    session.entries[3].duration_ms = Some(120_000);
    let mut library = imported(&[session]);
    let moved = track(
        &mut library,
        "/Volumes/New SSD/House/Deep/moved.mp3",
        "moved",
        10,
    );
    track(
        &mut library,
        "/Volumes/New SSD/Other/moved.mp3",
        "moved",
        10,
    );
    let normalized = track(&mut library, "/Library/Take_off.MP3", "Take off", 10);
    let converted = track(&mut library, "/Library/conversion.aiff", "conversion", 20);
    track(&mut library, "/Library/shared.mp3", "shared", 10);

    let history = history(&library);
    let log = history.log(&HistoryQuery::default()).expect("log");
    let verdicts: Vec<_> = log
        .iter()
        .rev()
        .map(|row| (row.method, row.track_id))
        .collect();
    assert_eq!(
        verdicts,
        [
            (MatchMethod::Relocated, Some(moved)),
            (MatchMethod::Normalized, Some(normalized)),
            (MatchMethod::Stem, Some(converted)),
            (MatchMethod::InsufficientEvidence, None),
            (MatchMethod::None, None),
        ]
    );
    let page = history.reconciliation(&ReconciliationQuery {
        include_matched: true,
        search: "moved".to_owned(),
        ..ReconciliationQuery::default()
    });
    assert_eq!(page.total, 1);
    assert_eq!(page.rows[0].candidates.len(), 2);
    assert_eq!(page.rows[0].candidates[0].track_id, moved);
    assert_eq!(
        page.rows[0].candidates[0].method,
        Some(MatchMethod::Relocated)
    );

    let report = all(&library);
    assert_eq!(report.totals.matched_plays, 3);
    assert_eq!(
        report
            .record
            .matching
            .iter()
            .find(|row| row.method == MatchMethod::InsufficientEvidence)
            .expect("count")
            .plays,
        1
    );
}

#[test]
fn decisions_survive_reopening_reimport_and_library_updates() {
    let dir = TempDir::new().expect("directory");
    let db = dir.path().join("library.sqlite");
    let mut library = Library::open(&db).expect("library");
    let first = night(START, &["shared", "other", "shared"]);
    let mut reused = night(START + DAY, &["shared"]);
    reused.entries[0].title = Some("An unrelated edit".to_owned());
    let sources = serato(&[first, reused]);
    import(&library, &sources.sources, NOW).expect("import");
    let old = track(&mut library, "/Users/dj/Old/shared.mp3", "shared", 40);
    let new = track(&mut library, "/Library/shared.mp3", "shared", 40);
    let manual = track(
        &mut library,
        "/Library/Catalogue 23.wav",
        "Manual choice",
        60,
    );
    let initial = history(&library);
    let page = initial.reconciliation(&ReconciliationQuery {
        include_matched: true,
        search: "shared".to_owned(),
        ..ReconciliationQuery::default()
    });
    assert_eq!(page.total, 2);
    let group = page
        .rows
        .iter()
        .find(|row| row.loads == 2)
        .expect("shared source");
    assert_eq!(group.track_id, Some(old));
    assert_eq!(group.candidates[0].track_id, old);
    assert_eq!(group.candidates[1].track_id, new);

    initial
        .set_reconciliation_decision(&library, group.entry_id, old, HistoryDecision::Reject)
        .expect("reject");
    let rejected = history(&library);
    let entries = rejected.log(&HistoryQuery::default()).expect("log");
    assert_eq!(
        entries
            .iter()
            .filter(|row| row.method == MatchMethod::Rejected)
            .count(),
        2
    );
    rejected
        .set_reconciliation_decision(&library, group.entry_id, manual, HistoryDecision::Associate)
        .expect("associate");
    library.set_missing(&[old], Some(NOW)).expect("missing");
    drop(library);

    let library = Library::open(&db).expect("reopen");
    import(&library, &sources.sources, NOW + 1).expect("reimport");
    let reopened = history(&library);
    let page = reopened.reconciliation(&ReconciliationQuery::default());
    let row = page
        .rows
        .iter()
        .find(|row| row.entry_id == group.entry_id)
        .expect("saved");
    assert_eq!(row.track_id, Some(manual));
    assert_eq!(row.method, MatchMethod::Manual);
    assert_eq!(row.candidates[0].decision, Some(HistoryDecision::Associate));
    assert_eq!(
        row.candidates.last().expect("rejected").decision,
        Some(HistoryDecision::Reject)
    );
    assert_eq!(
        all(&library)
            .tracks
            .iter()
            .find(|row| row.song.track_id == Some(manual))
            .expect("plays for linked track")
            .plays,
        2
    );
    reopened
        .set_reconciliation_decision(&library, group.entry_id, manual, HistoryDecision::Clear)
        .expect("clear");
    assert!(
        history(&library)
            .log(&HistoryQuery::default())
            .expect("log")
            .iter()
            .any(|row| row.track_id == Some(new))
    );

    // Bringing the original track back does not undo its rejection.
    library.set_missing(&[old], None).expect("returned");
    let reopened = history(&library);
    let rows = reopened.log(&HistoryQuery::default()).expect("log");
    assert_eq!(
        rows.iter()
            .filter(|row| row.method == MatchMethod::Rejected)
            .count(),
        2
    );
    assert_eq!(rows[0].method, MatchMethod::InsufficientEvidence);
    reopened
        .set_reconciliation_decision(&library, group.entry_id, old, HistoryDecision::Clear)
        .expect("undo rejection");
    assert_eq!(
        history(&library)
            .log(&HistoryQuery::default())
            .expect("log")
            .iter()
            .filter(|row| row.track_id == Some(old))
            .count(),
        2
    );
}

#[test]
fn a_reimport_can_enrich_a_reviewed_load_without_losing_its_decision() {
    let mut library = Library::open_in_memory().expect("library");
    let target = track(&mut library, "/Library/chosen.wav", "chosen", 200);
    let mut session = NewSession {
        source_key: START.to_string(),
        started_at: START * 1_000,
        entries: vec![NewEntry {
            loaded_at: START * 1_000,
            released_at: Some((START + 180) * 1_000),
            deck: 1,
            marked_played: Some(true),
            title: Some("Originally recorded title".to_owned()),
            ..NewEntry::default()
        }],
        ..NewSession::default()
    };
    library
        .import_play_history(DjApp::Serato, &[], NOW, &[session.clone()])
        .expect("import");
    let before = history(&library);
    let entry = before.log(&HistoryQuery::default()).expect("log")[0].id;
    before
        .set_reconciliation_decision(&library, entry, target, HistoryDecision::Associate)
        .expect("link");

    session.entries[0].path = Some("/Newly recorded path/track.wav".to_owned());
    session.entries[0].artist = Some("Newly recorded artist".to_owned());
    let changes = library
        .import_play_history(DjApp::Serato, &[], NOW + 1, &[session])
        .expect("reimport");
    assert_eq!(changes.entries_updated, 1);
    let after = history(&library);
    let log = after.log(&HistoryQuery::default()).expect("log");
    assert_eq!(log[0].id, entry);
    assert_eq!(log[0].method, MatchMethod::Manual);
    assert_eq!(log[0].track_id, Some(target));
    after
        .set_reconciliation_decision(&library, entry, target, HistoryDecision::Clear)
        .expect("clear");
    assert_eq!(
        history(&library)
            .log(&HistoryQuery::default())
            .expect("log")[0]
            .method,
        MatchMethod::None
    );
}

#[test]
fn an_inherited_decision_survives_corrections_to_a_later_load() {
    let mut library = Library::open_in_memory().expect("library");
    let target = track(&mut library, "/Library/chosen.wav", "chosen", 200);
    let first = NewEntry {
        loaded_at: START * 1_000,
        released_at: Some((START + 180) * 1_000),
        deck: 1,
        marked_played: Some(true),
        path: Some("/Recorded/unknown.wav".to_owned()),
        title: Some("Recorded title".to_owned()),
        artist: Some("Original artist".to_owned()),
        ..NewEntry::default()
    };
    let session = |entry: NewEntry| NewSession {
        source_key: entry.loaded_at.to_string(),
        started_at: entry.loaded_at,
        entries: vec![entry],
        ..NewSession::default()
    };
    let mut second = NewEntry {
        loaded_at: (START + DAY) * 1_000,
        released_at: Some((START + DAY + 180) * 1_000),
        ..first.clone()
    };
    library
        .import_play_history(DjApp::Serato, &[], NOW, &[session(first)])
        .expect("import");
    let before = history(&library);
    let id = before.log(&HistoryQuery::default()).expect("log")[0].id;
    before
        .set_reconciliation_decision(&library, id, target, HistoryDecision::Associate)
        .expect("link");

    library
        .import_play_history(DjApp::Serato, &[], NOW + 1, &[session(second.clone())])
        .expect("next import");
    let inherited = history(&library)
        .log(&HistoryQuery::default())
        .expect("log");
    assert_eq!(inherited[0].track_id, Some(target));
    second.artist = Some("Corrected artist".to_owned());
    library
        .import_play_history(DjApp::Serato, &[], NOW + 2, &[session(second)])
        .expect("corrected");
    let corrected = history(&library)
        .log(&HistoryQuery::default())
        .expect("log");
    assert_eq!(corrected[0].id, inherited[0].id);
    assert_eq!(corrected[0].method, MatchMethod::Manual);
    assert_eq!(corrected[0].track_id, Some(target));
}

#[test]
fn filename_version_conflicts_stay_open_even_when_tags_and_tempo_match() {
    let mut session = night(START, &["song"]);
    let load = &mut session.entries[0];
    load.path = Some("/Old/Song (Radio Edit).mp3".to_owned());
    load.file_name = Some("Song (Radio Edit).mp3".to_owned());
    let mut library = imported(&[session]);
    let extended = track(
        &mut library,
        "/Library/Song (Extended Mix).mp3",
        "song",
        300,
    );
    let page = history(&library).reconciliation(&ReconciliationQuery::default());
    assert_eq!(page.total, 1);
    let row = &page.rows[0];
    assert_eq!(row.method, MatchMethod::InsufficientEvidence);
    assert!(row.track_id.is_none());
    assert_eq!(row.candidates[0].track_id, extended);
    assert!(
        row.candidates[0]
            .evidence
            .contains(&super::matching::MatchEvidence::VersionConflict)
    );
}

#[test]
fn different_file_sizes_on_the_same_path_have_independent_decisions() {
    let mut session = night(START, &["shared", "shared"]);
    session.entries[0].file_size = Some(10);
    session.entries[1].file_size = Some(20);
    let mut library = imported(&[session]);
    let first = track(&mut library, "/Library/A/shared.mp3", "shared", 10);
    let second = track(&mut library, "/Library/B/shared.mp3", "shared", 20);
    let page = history(&library).reconciliation(&ReconciliationQuery {
        include_matched: true,
        ..ReconciliationQuery::default()
    });
    assert_eq!(page.total, 2);
    assert_eq!(
        (page.rows[0].file_size, page.rows[0].track_id),
        (Some(20), Some(second))
    );
    assert_eq!(
        (page.rows[1].file_size, page.rows[1].track_id),
        (Some(10), Some(first))
    );

    history(&library)
        .set_reconciliation_decision(
            &library,
            page.rows[0].entry_id,
            second,
            HistoryDecision::Associate,
        )
        .expect("keep second link");
    let rows = history(&library)
        .log(&HistoryQuery::default())
        .expect("log");
    assert_eq!(
        (rows[0].method, rows[0].track_id),
        (MatchMethod::Manual, Some(second))
    );
    assert_eq!(
        (rows[1].method, rows[1].track_id),
        (MatchMethod::FileName, Some(first))
    );
}

#[test]
fn scanning_a_library_root_reconsiders_imported_entries() {
    let dir = TempDir::new().expect("directory");
    let music = dir.path().join("Music/Deep");
    std::fs::create_dir_all(&music).expect("music");
    let mut night = night(START, &["found"]);
    let entry = &mut night.entries[0];
    entry.path = Some("/Volumes/Old/Music/Deep/found.wav".to_owned());
    entry.file_name = Some("found.wav".to_owned());
    entry.duration_ms = Some(1_000);
    let mut library = imported(&[night]);
    crate::scan::add_root(&library, dir.path()).expect("root");
    crate::scan::scan_library(&mut library, &|_| {}).expect("empty scan");
    assert_eq!(all(&library).totals.matched_plays, 0);
    overtone_testkit::write_fixture(
        &music.join("found.wav"),
        &overtone_testkit::Signal {
            seconds: 1.0,
            ..overtone_testkit::Signal::cd(18_000.0)
        },
        overtone_testkit::Fixture::Wav { bits: 16 },
    )
    .expect("fixture");
    crate::scan::scan_library(&mut library, &|_| {}).expect("rescan");
    let log = history(&library)
        .log(&HistoryQuery::default())
        .expect("log");
    assert_eq!(log[0].method, MatchMethod::Relocated);
    assert!(log[0].track_id.is_some());
}

// Rules

#[test]
fn both_sides_of_every_threshold() {
    let mut short = load(START, 59, 1, "short");
    let mut exact = load(START + 60, 60, 2, "exact");
    let mut unmarked = load(START + 120, 300, 1, "unmarked");
    unmarked.marked_played = false;
    let mut no_end = load(START + 180, 0, 2, "open");
    no_end.released_at = None;
    // Same track again within 30 minutes, then after.
    let again = load(START + 60 + 1800, 300, 1, "exact");
    let later = load(START + 60 + 1801, 300, 2, "exact");
    for entry in [&mut short, &mut exact] {
        entry.key = None;
    }
    let session = HistorySession {
        started_at: START,
        entries: vec![short, exact, unmarked, no_end, again, later],
        ..HistorySession::default()
    };
    let library = imported(&[session]);
    let verdicts: Vec<_> = history(&library)
        .log(&HistoryQuery::default())
        .expect("log")
        .into_iter()
        .rev()
        .map(|row| row.not_counted)
        .collect();
    assert_eq!(
        verdicts,
        [
            Some(NotCounted::TooShort),
            None,
            Some(NotCounted::NotMarked),
            Some(NotCounted::NoRelease),
            Some(NotCounted::Repeat),
            None,
        ]
    );
}

#[test]
fn a_set_needs_five_plays_and_ends_after_a_long_gap() {
    let names = ["a", "b", "c", "d", "e"];
    let mut two = night(START, &names);
    let gap = START + 4 * 180 + 30 * 60;
    let mut rest = night(gap, &["f", "g"]).entries;
    two.entries.append(&mut rest);
    let library = imported(&[two.clone(), night(START + DAY, &names[..4])]);
    let found = all(&library);
    assert_eq!(found.totals.sets, 1);
    assert_eq!(found.sets[0].plays, 7, "30 minutes is still one set");
    assert_eq!((found.totals.plays, found.totals.plays_in_sets), (11, 7));
    // Six gaps, one capped at ten minutes, and four minutes for the last;
    // then three gaps and the last.
    assert_eq!(
        found.totals.playing_ms,
        ((5 * 3 + 10 + 4) + (3 * 3 + 4)) * 60_000
    );

    for entry in &mut two.entries[5..] {
        entry.loaded_at += 1;
        entry.released_at = entry.released_at.map(|at| at + 1);
    }
    let found = all(&imported(&[two]));
    assert_eq!((found.totals.sets, found.sets[0].plays), (1, 5));
    let strict = HistoryQuery {
        rules: PlayRules {
            min_set_plays: 2,
            ..PlayRules::default()
        },
        ..HistoryQuery::default()
    };
    assert_eq!(
        report(&imported(&[night(START, &["a", "b"])]), &strict)
            .totals
            .sets,
        1
    );
}

#[test]
fn a_night_past_midnight_is_one_set_on_the_day_it_started() {
    // Two hours ahead of UTC: 20:00 UTC is 22:00, and the 41st track is past
    // midnight.
    let names: Vec<String> = (0..45).map(|n| format!("t{n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let library = imported(&[night(START, &names)]);
    let zone = TimeZone::fixed(jiff::tz::offset(2));
    let history = History::load(&library, zone).expect("load");
    let on = |from: &str| HistoryQuery {
        from: Some(from.to_owned()),
        to: Some(from.to_owned()),
        ..HistoryQuery::default()
    };
    let friday = history.report(&library, &on("2024-01-05")).expect("report");
    assert_eq!((friday.totals.plays, friday.totals.sets), (45, 1));
    assert_eq!(friday.sets[0].start, "22:00");
    assert_eq!((friday.clock.hours[22], friday.clock.weekdays[4]), (1, 1));
    let saturday = history.report(&library, &on("2024-01-06")).expect("report");
    assert_eq!(saturday.totals.plays, 0);
    assert!(history.report(&library, &on("yesterday")).is_err());
}

// Statistics

#[test]
fn a_pair_that_only_appears_together_stands_out() {
    let sessions: Vec<HistorySession> = (0..40)
        .map(|week| {
            let mut names = vec![
                format!("w{week}a"),
                format!("w{week}b"),
                format!("w{week}c"),
            ];
            // Together in 8 sets of 40. The third is in the other 32.
            if week % 5 == 0 {
                names.extend(["hook".to_owned(), "drop".to_owned()]);
            } else {
                names.extend(["usual".to_owned(), format!("w{week}d")]);
            }
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            night(START + week * 7 * DAY, &names)
        })
        .collect();
    let together = all(&imported(&sessions)).together;
    assert_eq!(together.tested, 3);
    assert_eq!(together.pairs.len(), 1);
    let pair = &together.pairs[0];
    assert_eq!((pair.sets, pair.a.title.len()), (8, 4));
    // In 8 of 40 sets each, all of 5 tracks: about 8 * 8 / 40, and less for
    // the place the first one takes.
    assert!((1.3..1.6).contains(&pair.expected), "{}", pair.expected);
}

/// Twelve weekly sets with one pair that always comes back.
fn seasons() -> Vec<HistorySession> {
    (0..12)
        .map(|week| {
            let fresh: Vec<String> = (0..4).map(|n| format!("w{week}n{n}")).collect();
            let mut names: Vec<&str> = fresh.iter().map(String::as_str).collect();
            names.insert(1, "hook");
            names.insert(2, "drop");
            night(START + week * 7 * DAY, &names)
        })
        .collect()
}

#[test]
fn hand_counted_statistics() {
    let found = all(&imported(&seasons()));
    assert_eq!(found.totals.plays, 72);
    assert_eq!(found.totals.tracks, 50);
    assert_eq!(found.totals.played_once, 48);
    assert_eq!(found.totals.pace_seconds, Some(180.0));
    assert_eq!((found.tracks[0].plays, found.tracks[0].sets), (12, 12));
    assert_eq!(found.months.iter().map(|m| m.plays).sum::<usize>(), 72);
    assert_eq!(
        found.months.first().map(|m| m.month.as_str()),
        Some("2024-01")
    );

    let pairs = &found.transitions.pairs;
    assert_eq!(pairs.len(), 1);
    assert_eq!(
        (pairs[0].from.title.as_str(), pairs[0].to.title.as_str()),
        ("hook", "drop")
    );
    assert_eq!((pairs[0].sets, pairs[0].sets_with_both), (12, 12));
    // Two ordered pairs, each adjacent with chance 1/6 in each of 12 sets:
    // 2 * P(Binomial(12, 1/6) >= 3).
    let binomial = |k: i32, ways: f64| ways * (1.0f64 / 6.0).powi(k) * (5.0f64 / 6.0).powi(12 - k);
    let expected = 2.0 * (1.0 - binomial(0, 1.0) - binomial(1, 12.0) - binomial(2, 66.0));
    assert!((found.transitions.pairs_by_chance - expected).abs() < 1e-9);

    assert_eq!(found.transitions.keys.changes, 60);
    assert_eq!(found.transitions.keys.same, 60);
    assert_eq!(found.transitions.keys.near_by_chance, Some(1.0));
    assert_eq!(found.transitions.bpm.same, 60);

    // The first ten sets are the start of the record.
    let fresh = &found.freshness;
    assert_eq!((fresh.sets, fresh.tracks, fresh.new_tracks), (2, 12, 8));
    assert_eq!(found.sets[0].shared_with_previous, Some(2));
    assert_eq!(found.sets[11].shared_with_previous, None);
    assert_eq!(found.together.tested, 1);
    // Both are in every set, so sharing every set says nothing.
    assert_eq!(found.together.pairs.len(), 0);
    assert_eq!(found.similarity.shared[0][1], 2);
    assert_eq!(found.similarity.shared[3][3], 6);
}

#[test]
fn a_regular_is_missed_after_fifteen_sets_without_it() {
    let sets = |after: i64| -> Vec<HistorySession> {
        (0..5 + after)
            .map(|day| {
                let first = if day < 5 {
                    "gone".to_owned()
                } else {
                    format!("x{day}")
                };
                night(START + day * DAY, &[&first, "a", "b", "c", "d"])
            })
            .collect()
    };
    assert!(all(&imported(&sets(14))).not_lately.is_empty());
    let found = all(&imported(&sets(15))).not_lately;
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].sets, found[0].sets_since), (5, 15));
}

#[test]
fn keys_and_tempos_fold_and_compare_with_a_random_order() {
    let mut session = night(START, &["a", "b", "c", "d", "e"]);
    let keys = ["8A", "9A", "9B", "3A", ""];
    let bpms = [100.0, 200.0, 103.0, 120.0, 0.0];
    for ((entry, key), bpm) in session.entries.iter_mut().zip(keys).zip(bpms) {
        entry.key = Some(key.to_owned());
        entry.bpm = Some(bpm);
    }
    let moves = all(&imported(&[session])).transitions;
    let keys = moves.keys;
    assert_eq!(
        (keys.changes, keys.same, keys.step, keys.relative),
        (3, 0, 1, 1)
    );
    // Of six pairs with both keys, 8A-9A and 9A-9B are neighbors.
    assert!((keys.near_by_chance.expect("known") - 2.0 / 6.0).abs() < 1e-9);
    // 100 to 200 is the same tempo doubled, then up 3%, then up 16.5%.
    let bpm = moves.bpm;
    assert_eq!(
        (bpm.changes, bpm.same, bpm.faster, bpm.slower),
        (3, 1, 2, 0)
    );
    assert_eq!(bpm.within_six, 2);
    let bins: Vec<_> = bpm
        .bins
        .iter()
        .filter(|bin| bin.count > 0)
        .map(|bin| (bin.label.as_str(), bin.count))
        .collect();
    assert_eq!(bins, [("Same", 1), ("+2% to +4%", 1), ("+10% or more", 1)]);
    assert_eq!(bpm.bins[bpm.bins.len() / 2].label, "Same");
}

#[test]
fn library_facts_join_through_the_matched_track() {
    let mut library = Library::open_in_memory().expect("open");
    let a = track(&mut library, "/Users/dj/New/a.mp3", "a", 1);
    let b = track(&mut library, "/Users/dj/New/b.mp3", "b", 1);
    let unplayed = track(&mut library, "/Users/dj/New/z.mp3", "z", 1);
    let deep = library
        .create_vibe(&"Dubs/Deep".parse().expect("path"))
        .expect("vibe");
    library
        .assign_vibe(&[a, unplayed], deep.id)
        .expect("assign");
    let mut flagged = QualityReport {
        verdict: QualityVerdict::Suspect,
        review: ReviewStatus::Unreviewed,
        ..quality()
    };
    library.save_quality_report(a, &flagged).expect("save");
    flagged.verdict = QualityVerdict::Pass;
    library.save_quality_report(b, &flagged).expect("save");
    import(
        &library,
        &serato(&[night(START, &["a", "b", "c"]), night(START + DAY, &["a"])]).sources,
        NOW,
    )
    .expect("import");

    let found = all(&library);
    assert_eq!(found.never_played, [unplayed]);
    assert_eq!((found.totals.matched_plays, found.totals.plays), (3, 4));
    let quality = &found.quality;
    assert_eq!(
        (
            quality.library_tracks,
            quality.checked_tracks,
            quality.flagged_tracks,
            quality.flagged_plays
        ),
        (2, 2, 1, 2)
    );
    // The parent vibe counts what is nested in it.
    let vibes: Vec<_> = found
        .vibes
        .vibes
        .iter()
        .map(|v| (v.name.as_str(), v.played, v.tracks, v.plays))
        .collect();
    assert_eq!(vibes, [("Dubs", 1, 2, 2), ("Dubs/Deep", 1, 2, 2)]);
    assert_eq!(
        (found.vibes.library_played, found.vibes.library_tracks),
        (2, 3)
    );
    let decade = &found.owned[2];
    assert_eq!(
        (
            decade.bins[0].label.as_str(),
            decade.bins[0].plays,
            decade.bins[0].owned
        ),
        ("2010s", 3, 3)
    );
    assert!(!decade.sparse);
    assert!(found.owned[4].sparse, "no track has a label");
}

fn quality() -> QualityReport {
    QualityReport {
        verdict: QualityVerdict::Pass,
        cutoff_hz: None,
        confidence: None,
        reason: None,
        analyzer_version: 1,
        analyzed_at: 1,
        review: ReviewStatus::Unreviewed,
        reviewed_at: None,
        spectral_verdict: None,
        spectral_confidence: None,
        model: None,
        bit_depth_padded: false,
    }
}

#[test]
fn an_ignored_set_leaves_every_statistic_and_can_come_back() {
    let library = imported(&seasons());
    let query = HistoryQuery::default();
    let before = all(&library);
    let set = before.sets[0].id;
    label_set(
        &library,
        &history(&library),
        &query,
        set,
        Some(SetLabel::Ignored),
    )
    .expect("label");
    let ignored = all(&library);
    // As if that night had never been imported.
    let mut without = seasons();
    without.pop();
    let without = all(&imported(&without));
    assert_eq!(ignored.totals, without.totals);
    assert_eq!(ignored.transitions, without.transitions);
    assert_eq!(ignored.freshness.new_tracks, without.freshness.new_tracks);
    assert_eq!(ignored.months, without.months);
    assert_eq!(ignored.ignored_sets.len(), 1);
    assert_eq!(ignored.record.entries, 72, "the log still has it");

    label_set(&library, &history(&library), &query, set, None).expect("label");
    assert_eq!(all(&library), before);
    assert!(label_set(&library, &history(&library), &query, 9999, None).is_err());
}

#[test]
fn every_statistic_answers_to_the_same_filter() {
    let library = imported(&seasons());
    let history = history(&library);
    let unfiltered = all(&library);
    for set in &unfiltered.sets[..3] {
        label_set(
            &library,
            &history,
            &HistoryQuery::default(),
            set.id,
            Some(SetLabel::Gig),
        )
        .expect("label");
    }
    let history = self::history(&library);
    let day = |week: i64| {
        jiff::Timestamp::from_second(START + week * 7 * DAY)
            .expect("time")
            .to_zoned_datetime(TimeZone::UTC)
            .date()
            .to_string()
    };
    let queries = [
        (HistoryQuery::default(), 12),
        (
            HistoryQuery {
                sets: SetFilter::Gig,
                ..HistoryQuery::default()
            },
            3,
        ),
        (
            HistoryQuery {
                sets: SetFilter::Practice,
                ..HistoryQuery::default()
            },
            0,
        ),
        (
            HistoryQuery {
                sets: SetFilter::Mixed,
                ..HistoryQuery::default()
            },
            12,
        ),
        (
            HistoryQuery {
                from: Some(day(2)),
                to: Some(day(5)),
                ..HistoryQuery::default()
            },
            4,
        ),
        (
            HistoryQuery {
                set: Some(unfiltered.sets[4].id),
                ..HistoryQuery::default()
            },
            1,
        ),
        (
            HistoryQuery {
                rules: PlayRules {
                    min_seconds: 301,
                    ..PlayRules::default()
                },
                ..HistoryQuery::default()
            },
            0,
        ),
    ];
    for (query, sets) in queries {
        let found = history.report(&library, &query).expect("report");
        let plays = found.totals.plays;
        assert_eq!((found.totals.sets, plays), (sets, sets * 6), "{query:?}");
        let sum = |counts: &mut dyn Iterator<Item = usize>| counts.sum::<usize>();
        assert_eq!(found.sets.len(), sets);
        assert_eq!(sum(&mut found.sets.iter().map(|s| s.plays)), plays);
        assert_eq!(sum(&mut found.tracks.iter().map(|t| t.plays)), plays);
        assert_eq!(sum(&mut found.artists.iter().map(|a| a.plays)), plays);
        assert_eq!(sum(&mut found.months.iter().map(|m| m.plays)), plays);
        assert_eq!(sum(&mut found.days.iter().map(|d| d.plays)), plays);
        assert_eq!(sum(&mut found.decks.iter().map(|d| d.count)), plays);
        assert_eq!(sum(&mut found.clock.hours.iter().copied()), sets);
        assert_eq!(
            sum(&mut found.record.matching.iter().map(|m| m.plays)),
            plays
        );
        assert_eq!(found.transitions.changes, plays - sets);
        assert_eq!(sum(&mut found.pace.iter().map(|p| p.count)), plays - sets);

        // The log, the exports, a track, a set and a comparison agree too.
        let log = history.log(&query).expect("log");
        assert_eq!(
            log.iter().filter(|row| row.not_counted.is_none()).count(),
            plays
        );
        let rows = |table| {
            let csv = history.csv(&library, &query, table).expect("csv");
            csv.lines().count() - 1
        };
        assert_eq!(rows(HistoryTable::Plays), plays);
        assert_eq!(rows(HistoryTable::Sets), sets);
        assert_eq!(rows(HistoryTable::Tracks), found.tracks.len());
        assert_eq!(rows(HistoryTable::Pairs), found.transitions.pairs.len());
        let compared = history.compare(&query, &query).expect("compare");
        assert_eq!(compared.a.totals, found.totals);
        assert_eq!(compared.b.freshness, found.freshness);
        assert_eq!(compared.shared_tracks, found.tracks.len());
        if let Some(top) = found.tracks.first() {
            let one = history
                .track(&query, &top.song.key)
                .expect("track")
                .expect("played");
            assert_eq!(&one.track, top);
            assert_eq!(one.plays.len(), top.plays);
            assert_eq!(sum(&mut one.months.iter().map(|m| m.plays)), top.plays);
        }
        if let Some(set) = found.sets.first() {
            let one = history.set(&query, set.id).expect("set").expect("there");
            assert_eq!(&one.set, set);
            assert_eq!(one.plays.len(), set.plays);
        }
    }
}

#[test]
fn an_empty_history_reports_nothing_and_does_not_fail() {
    let library = Library::open_in_memory().expect("open");
    let found = all(&library);
    assert_eq!(found.totals, HistoryTotals::default());
    assert!(found.concentration.is_none() && found.months.is_empty());
    assert!(
        history(&library)
            .track(&HistoryQuery::default(), "track:1")
            .expect("ok")
            .is_none()
    );
}

#[test]
fn csv_quotes_what_it_must() {
    let mut session = night(START, &["a"]);
    session.entries[0].title = Some("Say \"yes\", again".to_owned());
    let library = imported(&[session]);
    let csv = history(&library)
        .csv(&library, &HistoryQuery::default(), HistoryTable::Plays)
        .expect("csv");
    assert!(csv.contains(",\"Say \"\"yes\"\", again\","), "{csv}");
}

#[test]
fn a_track_played_again_after_another_is_a_second_play() {
    let library = imported(&[night(START, &["a", "b", "a"]), night(START + DAY, &["a"])]);
    let found = all(&library);
    assert_eq!((found.tracks[0].plays, found.totals.tracks), (3, 2));
}

#[test]
fn a_label_holds_whatever_the_rules_make_of_the_night() {
    let relaxed = HistoryQuery::default();
    let with = |change: fn(&mut PlayRules)| {
        let mut query = HistoryQuery::default();
        change(&mut query.rules);
        query
    };
    // Eight plays. The first was on deck for 70 seconds, there's a quarter of
    // an hour in the middle, and a short load on either side.
    let mut session = night(START, &["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"]);
    session.entries[0].released_at = Some(START + 20);
    session.entries[1].released_at = Some(START + 180 + 70);
    for entry in &mut session.entries[6..] {
        entry.loaded_at += 900;
        entry.released_at = entry.released_at.map(|at| at + 900);
    }
    session.entries[9].released_at = Some(session.entries[9].loaded_at + 20);
    let other = night(START + DAY, &["k", "l", "m", "n", "o"]);
    for label in [SetLabel::Ignored, SetLabel::Gig, SetLabel::Practice] {
        let library = imported(&[session.clone(), other.clone()]);
        let set = all(&library).sets[1].id;
        label_set(&library, &history(&library), &relaxed, set, Some(label)).expect("label");
        for (query, plays) in [
            (relaxed.clone(), 8),
            (with(|r| r.min_seconds = 90), 7),
            (with(|r| r.max_gap_minutes = 10), 8),
            (with(|r| r.min_seconds = 0), 10),
        ] {
            let log = history(&library).log(&query).expect("log");
            if label == SetLabel::Ignored {
                let found = report(&library, &query);
                assert_eq!(found.totals.plays, 5, "{query:?}");
                let ignored = log
                    .iter()
                    .filter(|row| row.not_counted == Some(NotCounted::Ignored));
                assert_eq!(ignored.count(), plays, "{query:?}");
            } else {
                let sets = if label == SetLabel::Gig {
                    SetFilter::Gig
                } else {
                    SetFilter::Practice
                };
                let filtered = HistoryQuery {
                    sets,
                    ..with(|r| r.min_set_plays = 2)
                };
                let filtered = HistoryQuery {
                    rules: PlayRules {
                        min_set_plays: 2,
                        ..query.rules
                    },
                    ..filtered
                };
                let found = report(&library, &filtered);
                assert_eq!(found.totals.plays, plays, "{query:?}");
            }
        }
    }
}

#[test]
fn a_track_after_an_ignored_set_is_not_its_repeat() {
    let first = night(START, &["a", "b", "c", "d", "e"]);
    let library = imported(std::slice::from_ref(&first));
    let set = all(&library).sets[0].id;
    let query = HistoryQuery::default();
    let label = Some(SetLabel::Ignored);
    label_set(&library, &history(&library), &query, set, label).expect("label");
    // The same session goes on, from the track the ignored set ended with.
    let session = night(START, &["a", "b", "c", "d", "e", "e", "f"]);
    import(&library, &serato(&[session]).sources, NOW + 2).expect("import");
    assert_eq!(all(&library).totals.plays, 2);
    let log = history(&library).log(&query).expect("log");
    assert!(
        log.iter()
            .all(|row| row.not_counted != Some(NotCounted::Repeat))
    );
}

#[test]
fn sets_with_different_labels_never_become_one() {
    // Three groups of five, 40 minutes apart.
    let mut session = night(START, &["a", "b", "c", "d", "e"]);
    for (at, names) in [
        (1, ["f", "g", "h", "i", "j"]),
        (2, ["k", "l", "m", "n", "o"]),
    ] {
        session
            .entries
            .extend(night(START + at * 52 * 60, &names).entries);
    }
    let library = imported(&[session]);
    let query = HistoryQuery::default();
    let sets: Vec<i64> = all(&library).sets.iter().rev().map(|s| s.id).collect();
    assert_eq!(sets.len(), 3);
    let label = |set: usize, label| {
        label_set(&library, &history(&library), &query, sets[set], label).expect("label");
    };
    let wide = HistoryQuery {
        rules: PlayRules {
            max_gap_minutes: 60,
            ..PlayRules::default()
        },
        ..HistoryQuery::default()
    };
    let sizes = || -> Vec<(usize, Option<SetLabel>)> {
        let found = report(&library, &wide);
        found
            .sets
            .iter()
            .rev()
            .map(|s| (s.plays, s.label))
            .collect()
    };
    assert_eq!(sizes(), [(15, None)]);
    // A gig takes in what follows it, up to another label.
    label(0, Some(SetLabel::Gig));
    assert_eq!(sizes(), [(15, Some(SetLabel::Gig))]);
    label(2, Some(SetLabel::Practice));
    assert_eq!(
        sizes(),
        [(10, Some(SetLabel::Gig)), (5, Some(SetLabel::Practice))]
    );
    // Only what was ignored is left out.
    label(0, None);
    label(2, None);
    label(1, Some(SetLabel::Ignored));
    assert_eq!(sizes(), [(5, None), (5, None)]);
    assert_eq!(report(&library, &wide).ignored_sets[0].plays, 5);
}

#[test]
fn a_filter_never_makes_a_track_look_forgotten() {
    // "hook" is in 5 mixed sets, then 16 more pass. It was played again on
    // one deck in the middle of them, which the filter leaves out.
    let sets = |again: bool| -> Vec<HistorySession> {
        (0..21)
            .map(|day| {
                let own = format!("x{day}");
                let first = if day < 5 { "hook" } else { &own };
                let mut set = night(START + day * DAY, &[first, "a", "b", "c", "d"]);
                if day == 12 && again {
                    set = night(START + day * DAY, &["hook", "a", "b", "c", "d"]);
                    for entry in &mut set.entries {
                        entry.deck = Some(1);
                    }
                }
                set
            })
            .collect()
    };
    let mixed = HistoryQuery {
        sets: SetFilter::Mixed,
        ..HistoryQuery::default()
    };
    assert!(report(&imported(&sets(true)), &mixed).not_lately.is_empty());
    let library = imported(&sets(false));
    let found = report(&library, &mixed).not_lately;
    assert_eq!((found[0].sets, found[0].sets_since), (5, 16));
    // Looking only at the days it was played doesn't change what came after.
    let days = HistoryQuery {
        to: Some("2024-01-09".to_owned()),
        ..HistoryQuery::default()
    };
    assert_eq!(report(&library, &days).not_lately, found);
}

#[test]
fn chance_weighs_long_and_short_sets_by_their_changes() {
    // In random order a set of n has n - 1 changes, each as likely to be any
    // of its n * (n - 1) ordered pairs.
    let mut near = night(START, &["a", "b", "c", "d", "e"]);
    for (entry, bpm) in near
        .entries
        .iter_mut()
        .zip([100.0, 101.0, 102.0, 103.0, 104.0])
    {
        entry.bpm = Some(bpm);
    }
    let mut far = night(
        START + DAY,
        &["f", "g", "h", "i", "j", "k", "l", "m", "n", "o"],
    );
    for (entry, at) in far.entries.iter_mut().zip(0..) {
        let (key, bpm) = if at % 2 == 0 {
            ("1A", 100.0)
        } else {
            ("7A", 135.0)
        };
        (entry.key, entry.bpm) = (Some(key.to_owned()), Some(bpm));
    }
    let moves = all(&imported(&[near, far])).transitions;
    // All 4 changes of the first, and 4 in 9 of the second's 9.
    let expected = (4.0 + 4.0) / 13.0;
    assert!((moves.keys.near_by_chance.expect("known") - expected).abs() < 1e-9);
    assert!((moves.bpm.within_six_by_chance.expect("known") - expected).abs() < 1e-9);
}

#[test]
fn six_percent_is_the_limit_for_a_near_bpm() {
    let within = |bpm: f64| {
        let mut session = night(START, &["a", "b", "c", "d", "e"]);
        for (entry, at) in session.entries.iter_mut().zip(0..) {
            entry.bpm = Some(if at % 2 == 0 { 100.0 } else { bpm });
        }
        let found = all(&imported(&[session])).transitions.bpm;
        (found.within_six, found.within_six_by_chance.expect("known"))
    };
    assert_eq!(within(105.9), (4, 1.0));
    // Down from 106.2 is 5.8%, up to it is 6.2%.
    assert_eq!(within(106.2).0, 2);
    assert_eq!(within(106.5).0, 0);
}

#[test]
fn half_the_changes_on_another_deck_is_mixed() {
    let mixed = |decks: [i64; 5]| {
        let mut session = night(START, &["a", "b", "c", "d", "e"]);
        for (entry, deck) in session.entries.iter_mut().zip(decks) {
            entry.deck = Some(deck);
        }
        all(&imported(&[session])).totals.mixed_sets
    };
    assert_eq!(mixed([1, 2, 1, 1, 1]), 1, "two of four");
    assert_eq!(mixed([1, 2, 2, 2, 2]), 0, "one of four");
}

#[test]
fn a_new_track_gets_ninety_days_to_come_back() {
    // "back" is new on day 0 and returns on day `returns`; the record ends on
    // day `ends`.
    let fresh = |returns: i64, ends: i64| {
        let mut sets = vec![night(START, &["back", "a", "b", "c", "d"])];
        sets.push(night(START + returns * DAY, &["back", "e", "f", "g", "h"]));
        let mut last = night(START + ends * DAY, &["i"]);
        last.entries[0].marked_played = false;
        sets.push(last);
        let found = all(&imported(&sets)).freshness;
        (found.followed, found.played_again)
    };
    // Followed: the 5 of day 0, and the 4 of the second set if 90 days pass.
    assert_eq!(fresh(90, 180), (9, 1), "back on the 90th day");
    assert_eq!(fresh(91, 180), (5, 0), "a day late, and too new to follow");
    assert_eq!(fresh(10, 90), (5, 1));
    assert_eq!(fresh(10, 89), (0, 0), "not enough time for anything");
}

#[test]
fn dates_without_dashes_mean_the_same_everywhere() {
    let library = imported(&seasons());
    let history = history(&library);
    let from = |text: &str| HistoryQuery {
        from: Some(text.to_owned()),
        to: Some(text.replace("0202", "0301").replace("02-02", "03-01")),
        ..HistoryQuery::default()
    };
    let (dashed, plain) = (from("2024-02-02"), from("20240202"));
    let rows = |query| {
        history
            .csv(&library, query, HistoryTable::Entries)
            .expect("csv")
    };
    assert!(rows(&dashed).lines().count() > 1);
    assert_eq!(rows(&plain), rows(&dashed));
    let mut skipped = seasons();
    for entry in skipped.iter_mut().flat_map(|s| &mut s.entries) {
        entry.marked_played = false;
    }
    let library = imported(&skipped);
    let history = self::history(&library);
    let rows = |query| history.log(query).expect("log").len();
    assert_eq!(rows(&dashed), 5 * 6);
    assert_eq!(rows(&plain), rows(&dashed));
}

#[test]
fn a_spreadsheet_never_runs_a_title() {
    let mut session = night(START, &["a", "b", "c", "d", "e", "f"]);
    let odd = ["=1+1", "+x", "-x", "@x", "\tx", "\rx"];
    for (entry, title) in session.entries.iter_mut().zip(odd) {
        entry.title = Some(title.to_owned());
        entry.artist = Some("=HYPERLINK(1)".to_owned());
        entry.file_name = Some(format!("{}.mp3", entry.loaded_at));
    }
    // The database reader trims what is around a title, so go around it.
    let library = Library::open_in_memory().expect("open");
    let entries = session
        .entries
        .iter()
        .map(|entry| overtone_library::NewEntry {
            loaded_at: entry.loaded_at * 1000,
            released_at: entry.released_at.map(|at| at * 1000),
            marked_played: Some(true),
            title: entry.title.clone(),
            artist: entry.artist.clone(),
            file_name: entry.file_name.clone(),
            bpm: Some(-1.0),
            ..overtone_library::NewEntry::default()
        })
        .collect();
    let session = overtone_library::NewSession {
        source_key: "1".to_owned(),
        started_at: START * 1000,
        entries,
        ..overtone_library::NewSession::default()
    };
    library
        .import_play_history(DjApp::Serato, &[], NOW, &[session])
        .expect("import");
    let history = history(&library);
    for table in [
        HistoryTable::Entries,
        HistoryTable::Plays,
        HistoryTable::Sets,
        HistoryTable::Tracks,
        HistoryTable::Artists,
        HistoryTable::Pairs,
    ] {
        let csv = history
            .csv(&library, &HistoryQuery::default(), table)
            .expect("csv");
        for cell in csv.split([',', '\n']) {
            let cell = cell.trim_start_matches('"');
            let number = cell.trim().parse::<f64>().is_ok();
            assert!(
                number || !cell.starts_with(['=', '+', '-', '@', '\t']),
                "{cell:?} in {csv}"
            );
        }
        if table == HistoryTable::Plays {
            assert!(csv.contains(",'=1+1,'=HYPERLINK(1),"), "{csv}");
            assert!(csv.contains("\"'\rx\""), "{csv}");
            assert!(csv.contains(",-1,"), "numbers stay numbers: {csv}");
        }
    }
}
