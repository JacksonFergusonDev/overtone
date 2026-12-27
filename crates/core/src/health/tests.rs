use overtone_library::{AnalysisRecord, ScannedTrack};
use overtone_model::{
    AudioFormat, AudioProperties, ImportCheck, ImportFinding, IntegrityCheck, LoudnessReport,
    MetadataField, NewSuggestion, TrackId, TrackTags,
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
                provider: "fixture".into(),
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
