use overtone_library::{AnalysisRecord, ScannedTrack};
use overtone_model::{
    AudioFormat, AudioProperties, ImportCheck, ImportFinding, IntegrityCheck, LoudnessReport,
    MetadataField, NewSuggestion, Provider, TrackId, TrackTags,
};
use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

use super::*;

fn fixture(library: &mut Library, dir: &Path, name: &str, artist: Option<&str>) -> (TrackId, i64) {
    let path = dir.join(name);
    write_fixture(&path, &Signal::cd(20_000.0), Fixture::Wav { bits: 16 }).expect("write fixture");
    let file = path.metadata().expect("stat");
    let modified_at = unix_millis(file.modified().expect("modified"));
    let (id, _) = library
        .upsert_scanned(&ScannedTrack {
            path: path.display().to_string(),
            file_size: file.len(),
            modified_at,
            audio_hash: Some("fixture-payload".into()),
            properties: AudioProperties {
                format: Some(AudioFormat::Wav),
                ..AudioProperties::default()
            },
            tags: TrackTags {
                artist: artist.map(str::to_owned),
                title: Some(name.into()),
                ..TrackTags::default()
            },
            ..ScannedTrack::default()
        })
        .expect("index");
    (id, modified_at)
}

#[test]
fn combines_current_findings_and_keeps_scope_in_the_library() {
    let dir = TempDir::new().expect("tempdir");
    let mut library = Library::open_in_memory().expect("open");
    library
        .add_root(dir.path().to_str().expect("utf8"))
        .expect("root");
    let (a, modified) = fixture(&mut library, dir.path(), "a.wav", None);
    let (b, modified_b) = fixture(&mut library, dir.path(), "b.wav", Some("Artist"));
    let (c, _) = fixture(&mut library, dir.path(), "c.wav", Some("artist"));
    let (missing, _) = fixture(&mut library, dir.path(), "gone.wav", None);
    let (_, _) = fixture(&mut library, dir.path(), "changed.wav", None);
    let changed = library
        .track_by_path(&dir.path().join("changed.wav").display().to_string())
        .expect("query")
        .expect("changed track");
    std::fs::remove_file(dir.path().join("gone.wav")).expect("remove temporary file");
    std::fs::write(dir.path().join("changed.wav"), b"another size").expect("edit temporary file");
    let vibe = library
        .create_vibe(&"Occupied/Child".parse().expect("path"))
        .expect("vibe");
    library.assign_vibe(&[b], vibe.id).expect("assign");
    let empty = library
        .create_vibe(&"Empty".parse().expect("path"))
        .expect("vibe");

    let mut analyzed = overtone_audio::analysis::unchecked_report("low cutoff");
    analyzed.verdict = QualityVerdict::Warning;
    analyzed.analyzed_at = modified;
    library
        .save_analysis_batch(&[AnalysisRecord {
            track: a,
            report: analyzed,
            waveform: Some(vec![0]),
            loudness: Some(LoudnessReport {
                integrated_lufs: Some(-10.0),
                loudness_range_lu: None,
                true_peak_dbtp: Some(0.0),
                sample_peak_dbfs: Some(0.0),
                clipped_runs: 3,
                leading_silence_ms: 750,
            }),
        }])
        .expect("save audio");
    let mut stale = overtone_audio::analysis::unchecked_report("stale");
    stale.analyzed_at = modified_b.saturating_sub(60_000);
    library.save_quality_report(b, &stale).expect("save stale");
    let mut failed = overtone_audio::analysis::unchecked_report("decoder failed");
    failed.analyzed_at = library.track(c).expect("track").modified_at;
    library
        .save_quality_report(c, &failed)
        .expect("save failed");
    library
        .save_integrity_checks(&[IntegrityCheck {
            track_id: a,
            clean: false,
            edge_only: false,
            errors: vec!["bad frame".into()],
            error_count: 1,
            file_modified_at: modified,
            ffmpeg_version: "test".into(),
            checked_at: modified,
        }])
        .expect("integrity");
    library
        .save_import_checks(&[ImportCheck {
            track_id: a,
            file_modified_at: modified,
            checker_version: CHECKER_VERSION,
            checked_at: modified,
            findings: vec![
                ImportFinding {
                    issue: ImportIssue::DamagedSeratoData,
                    detail: "Invalid Serato BeatGrid".into(),
                    repairable: false,
                },
                ImportFinding {
                    issue: ImportIssue::WrongExtension,
                    detail: "Container differs from extension".into(),
                    repairable: true,
                },
                ImportFinding {
                    issue: ImportIssue::AmbiguousFirstFrame,
                    detail: "Hidden by default".into(),
                    repairable: false,
                },
            ],
        }])
        .expect("import");
    library
        .add_suggestions(
            b,
            &[NewSuggestion {
                field: MetadataField::Artist,
                value: "Another artist".into(),
                provider: Provider::Discogs,
                provider_ref: None,
                confidence: None,
            }],
        )
        .expect("suggest");

    let report = report(&library, true).expect("health");
    let has = |track, title| {
        report
            .findings
            .iter()
            .any(|finding| finding.track_id == Some(track) && finding.title == title)
    };
    for (track, title) in [
        (a, "Review audio quality"),
        (a, "Clipped samples"),
        (a, "Leading silence"),
        (a, "Audio decode errors"),
        (a, "Missing artist"),
        (a, "Wrong extension"),
        (a, "Damaged Serato data"),
        (a, "Duplicate audio payload"),
        (a, "No embedded artwork"),
        (a, "No vibe assigned"),
        (b, "Artist spelling varies"),
        (b, "Analysis out of date"),
        (c, "Analysis failed"),
        (missing, "Missing file"),
        (changed.id, "File changed since scan"),
    ] {
        assert!(has(track, title), "missing {title}: {:?}", report.findings);
    }
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.track_id == Some(b) && finding.title.starts_with("Conflicting"))
    );
    assert!(!has(a, "Info frame may shift cues"));
    assert!(!has(changed.id, "Duplicate audio payload"));
    assert!(!has(missing, "No embedded artwork"));
    assert_eq!(
        report
            .findings
            .iter()
            .filter_map(|finding| finding.vibe_id)
            .collect::<Vec<_>>(),
        [empty.id]
    );
    assert_eq!(report.snapshots.len(), 1);
}

#[test]
fn cached_refreshes_keep_review_state_and_capture_trends() {
    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("library.sqlite");
    let mut library = Library::open(&db).expect("open");
    library
        .add_root(dir.path().to_str().expect("utf8"))
        .expect("root");
    let (a, _) = fixture(&mut library, dir.path(), "a.wav", None);
    let first = report(&library, false).expect("first");
    let ids: Vec<_> = first
        .findings
        .iter()
        .filter(|finding| {
            finding.category == Category::Metadata || finding.category == Category::Artwork
        })
        .map(|finding| finding.id.clone())
        .collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(
        library.review_health_findings(&ids, true).expect("dismiss"),
        2
    );
    assert_eq!(
        library.review_health_findings(&ids, true).expect("repeat"),
        0
    );
    drop(library);
    let library = Library::open(&db).expect("reopen");
    let cached = report(&library, false).expect("cached");
    assert_eq!(cached.snapshots, first.snapshots);
    assert!(
        cached
            .findings
            .iter()
            .filter(|finding| ids.contains(&finding.id))
            .all(|finding| finding.dismissed)
    );

    library
        .set_user_field(a, MetadataField::Artist, Some("New artist"))
        .expect("artist");
    let updated = report(&library, true).expect("refresh");
    assert_eq!(updated.snapshots.len(), 2);
    assert_eq!(
        updated.snapshots[1]
            .counts
            .iter()
            .find(|count| count.category == Category::Artwork)
            .expect("artwork")
            .dismissed,
        1
    );
    assert_eq!(
        updated.snapshots[1]
            .counts
            .iter()
            .find(|count| count.category == Category::Metadata)
            .expect("metadata")
            .open,
        0
    );
    assert_eq!(
        library
            .review_health_findings(&ids, false)
            .expect("restore"),
        1
    );
    assert!(
        report(&library, false)
            .expect("restored")
            .findings
            .iter()
            .all(|finding| !finding.dismissed)
    );
}

#[test]
fn a_new_quality_result_keeps_the_listeners_replacement_request_visible() {
    let dir = TempDir::new().expect("tempdir");
    let mut library = Library::open_in_memory().expect("open");
    let (id, modified_at) = fixture(&mut library, dir.path(), "replacement.wav", Some("Artist"));
    let mut quality = overtone_audio::analysis::unchecked_report("spectral evidence");
    quality.analyzed_at = modified_at;
    quality.verdict = QualityVerdict::Warning;
    library
        .save_quality_report(id, &quality)
        .expect("old audit");
    library
        .set_review(id, ReviewStatus::ReplaceWanted)
        .expect("listen");

    let first = report(&library, true).expect("first health report");
    let request_id = &find_by_title(&first, "Replacement wanted").id;
    for verdict in [QualityVerdict::Pass, QualityVerdict::Inconclusive] {
        quality.verdict = verdict;
        library.save_quality_report(id, &quality).expect("reaudit");
        let rerun = report(&library, true).expect("refresh");
        assert_eq!(find_by_title(&rerun, "Replacement wanted").id, *request_id);
    }
}

#[cfg(unix)]
#[test]
fn stat_access_without_read_access_is_a_file_error() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().expect("tempdir");
    let mut library = Library::open_in_memory().expect("open");
    let (id, _) = fixture(&mut library, dir.path(), "unreadable.wav", Some("Artist"));
    let path = dir.path().join("unreadable.wav");
    let mode = |mode| {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    };
    mode(0o000);
    if File::open(&path).is_ok() {
        mode(0o600);
        return; // Root can still open a mode-000 file.
    }
    assert!(path.metadata().expect("stat still works").is_file());
    let result = report(&library, true);
    mode(0o600);
    let result = result.expect("health findings");
    let findings: Vec<_> = result
        .findings
        .iter()
        .filter(|finding| finding.track_id == Some(id))
        .collect();
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].category, Category::Files);
    assert_eq!(findings[0].severity, Severity::Error);
    assert_eq!(findings[0].title, "File unavailable");
}

#[test]
fn a_dismissed_decode_error_reopens_for_new_audio_or_diagnostics() {
    let dir = TempDir::new().expect("tempdir");
    let mut library = Library::open_in_memory().expect("open");
    let (id, modified) = fixture(&mut library, dir.path(), "decode.wav", Some("Artist"));
    let integrity = |file_modified_at, error: &str| IntegrityCheck {
        track_id: id,
        clean: false,
        edge_only: false,
        errors: vec![error.into()],
        error_count: 1,
        file_modified_at,
        ffmpeg_version: "test".into(),
        checked_at: file_modified_at,
    };
    library
        .save_integrity_checks(&[integrity(modified, "bad frame")])
        .expect("first check");
    let first = report(&library, true).expect("first report");
    let first_id = find_by_title(&first, "Audio decode errors").id.clone();
    library
        .review_health_findings(std::slice::from_ref(&first_id), true)
        .expect("dismiss");
    library
        .save_integrity_checks(&[integrity(modified, "bad CRC")])
        .expect("different diagnostics");
    let second = report(&library, true).expect("second report");
    let second_id = &find_by_title(&second, "Audio decode errors").id;
    assert_ne!(*second_id, first_id);
    library
        .review_health_findings(std::slice::from_ref(second_id), true)
        .expect("dismiss");

    let path = dir.path().join("decode.wav");
    let signal = Signal {
        seconds: 0.1,
        ..Signal::cd(16_000.0)
    };
    write_fixture(&path, &signal, Fixture::Wav { bits: 16 }).expect("replace scratch audio");
    let new = path.metadata().expect("current file");
    let modified_at = unix_millis(new.modified().expect("modified"));
    let (updated, _) = library
        .upsert_scanned(&ScannedTrack {
            path: path.display().to_string(),
            file_size: new.len(),
            modified_at,
            audio_hash: Some("new-audio-payload".into()),
            ..ScannedTrack::default()
        })
        .expect("rescan");
    assert_eq!(updated, id);
    library
        .save_integrity_checks(&[integrity(modified_at, "bad CRC")])
        .expect("same diagnostic");
    let third = report(&library, true).expect("third report");
    let reopened = find_by_title(&third, "Audio decode errors");
    assert_ne!(reopened.id, *second_id);
    assert!(!reopened.dismissed);
}

#[test]
fn successive_file_changes_before_a_scan_can_be_reviewed_separately() {
    let dir = TempDir::new().expect("tempdir");
    let mut library = Library::open_in_memory().expect("open");
    fixture(&mut library, dir.path(), "changed.wav", Some("Artist"));
    let path = dir.path().join("changed.wav");
    std::fs::write(&path, b"first edit").expect("edit scratch file");
    let first = report(&library, true).expect("first");
    let previous = find_by_title(&first, "File changed since scan");
    library
        .review_health_findings(std::slice::from_ref(&previous.id), true)
        .expect("dismiss");
    std::fs::write(path, b"second edit is a different size").expect("edit scratch file again");
    let second = report(&library, true).expect("second");
    let changed = find_by_title(&second, "File changed since scan");
    assert_ne!(changed.id, previous.id);
    assert!(!changed.dismissed);
}

fn find_by_title<'a>(report: &'a LibraryHealthReport, title: &str) -> &'a HealthFinding {
    report
        .findings
        .iter()
        .find(|finding| finding.title == title)
        .unwrap_or_else(|| panic!("Missing finding {title}: {:?}", report.findings))
}
