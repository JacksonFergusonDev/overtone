use std::path::{Path, PathBuf};
use std::sync::mpsc;

use overtone_library::ScannedTrack;
use overtone_model::{QualityReport, QualityVerdict, ReviewStatus, TrackId, TrackTags};
use overtone_sync_serato::history::fixture::{
    Connection, append_sessions, write_database, write_session_files,
};
use overtone_sync_serato::history::{HistoryEntry, HistorySession};
use tempfile::TempDir;

use super::*;

/// 2024-01-05 20:00 UTC, a Friday.
const START: i64 = 1_704_484_800;
const DAY: i64 = 86_400;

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
    import(&library, &serato(sessions).sources, 1).expect("import");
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
    let done = import(&library, &serato.sources, 1).expect("import");
    assert_eq!((done.sessions_added, done.entries_added), (1, 3));
    assert_eq!(listing(serato.dir.path()), before);

    let again = import(&library, &serato.sources, 2).expect("import");
    assert!(!again.changed());
    let refreshed = refresh(&library, &serato.sources, 3).expect("refresh");
    assert_eq!(refreshed.sources[0].status, HistoryImportStatus::Unchanged);

    append_sessions(&mut open, &[night(START + DAY, &["d"])]).expect("append");
    let refreshed = refresh(&library, &serato.sources, 4).expect("refresh");
    assert_eq!((refreshed.sessions_added, refreshed.entries_added), (1, 1));
}

fn connect(path: &Path) -> Connection {
    Connection::open(path).expect("open")
}

#[test]
fn a_refresh_never_reads_a_place_the_dj_has_not_imported_from() {
    let serato = serato(&[night(START, &["a"])]);
    let library = Library::open_in_memory().expect("open");
    let done = refresh(&library, &serato.sources, 1).expect("refresh");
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
        let done = import(&library, &serato.sources, at).expect("import");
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
    let done = import(&library, &serato.sources, 1).expect("import");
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
    let done = import(&library, &serato.sources, 2).expect("import");
    assert_eq!(done.sources[0].status, HistoryImportStatus::Failed);
    assert!(done.sources[0].message.is_some());
    assert_eq!(all(&library).record.entries, 4);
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

    let mut reused = load(START, 300, 1, "reused");
    reused.bpm = Some(90.0);
    let mut sized = load(START + 180, 300, 2, "twin");
    sized.file_size = Some(77);
    let mut streamed = load(START + 360, 300, 1, "moved");
    streamed.path = None;
    streamed.file_name = None;
    streamed.stream_uri = Some("streaming://tidal/5".to_owned());
    // Half time still agrees; the title is different.
    let mut half = load(START + 540, 300, 2, "moved");
    half.title = Some("moved (edit)".to_owned());
    half.bpm = Some(64.0);
    let mut session = night(START + 720, &["path", "conv", "tags", "twin"]);
    session
        .entries
        .splice(0..0, [reused, sized, streamed, half]);
    session.started_at = START;
    import(&library, &serato(&[session]).sources, 1).expect("import");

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
            (MatchMethod::None, None),
            (MatchMethod::FileName, Some(twin)),
            (MatchMethod::Streaming, None),
            (MatchMethod::FileName, Some(moved)),
            (MatchMethod::Path, Some(by_path)),
            (MatchMethod::Stem, Some(converted)),
            (MatchMethod::ArtistTitle, Some(renamed)),
            (MatchMethod::Ambiguous, None),
        ]
    );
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
    // 8 places each, over 40 sets of 5: 8 * 8 * (40 * 5 * 4) / 200^2.
    assert!((pair.expected - 1.28).abs() < 1e-9, "{}", pair.expected);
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
    assert_eq!(bpm.bins.iter().map(|bin| bin.count).sum::<usize>(), 3);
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
        1,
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
