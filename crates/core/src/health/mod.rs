//! Shared library health review. Refreshes read files and the library's latest
//! evidence, then write only the dashboard's own findings and trend counts.

mod artwork;
mod metadata;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::Path;
use std::time::SystemTime;

use overtone_audio::analysis::ANALYZER_VERSION;
use overtone_audio::import_check::CHECKER_VERSION;
pub use overtone_library::{
    HealthAction, HealthCategory, HealthFinding, HealthSeverity, LibraryHealthReport,
};
use overtone_library::{HealthEvidence, Library};
use overtone_model::{
    AudioFormat, ImportIssue, ImportSeverity, MetadataField, QualityVerdict, ReviewStatus, Track,
    TrackId, Vibe, is_audio_extension,
};

use crate::CoreError;
use crate::scan::unix_millis;

use HealthAction as Action;
use HealthCategory as Category;
use HealthSeverity as Severity;

/// Load the previous capture, or take a new one if requested or unavailable.
pub fn report(library: &Library, refresh: bool) -> Result<LibraryHealthReport, CoreError> {
    if !refresh && let Some(report) = library.saved_health_report()? {
        return Ok(report);
    }
    let sequence = library.begin_health_refresh()?;
    let captured_at = unix_millis(SystemTime::now());
    let evidence = library.health_evidence(CHECKER_VERSION)?;
    let hidden = crate::import_check::hidden_issues(library)?;
    let findings = collect(&evidence, &hidden);
    Ok(library.save_health_report(sequence, captured_at, findings)?)
}

fn collect(evidence: &HealthEvidence, hidden: &[ImportIssue]) -> Vec<HealthFinding> {
    let mut findings = Vec::new();
    let mut indexed_current = Vec::new();
    let mut oversized_artwork = HashSet::new();
    for track in &evidence.tracks {
        if evidence.remote_tracks.contains(&track.id) {
            continue;
        }
        let path = Path::new(&track.path);
        let metadata = match std::fs::metadata(path) {
            Ok(file) if file.is_file() => file,
            Ok(_) => {
                findings.push(missing_finding(
                    track,
                    "This path no longer points to a regular file.",
                ));
                continue;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                findings.push(missing_finding(
                    track,
                    "The file could not be found. Check whether its drive is connected.",
                ));
                continue;
            }
            Err(err) => {
                findings.push(unavailable_finding(track, &err));
                continue;
            }
        };
        let file = match File::open(path) {
            Ok(file) => file,
            Err(err) => {
                findings.push(unavailable_finding(track, &err));
                continue;
            }
        };

        if track.missing_since.is_some() {
            findings.push(track_finding(
                track,
                "unindexed_reappeared",
                Category::Files,
                Severity::Notice,
                "File is back on disk",
                "Rescan the library folder to clear its missing status.",
                Action::Files,
            ));
        }
        if !evidence
            .roots
            .iter()
            .any(|root| path.starts_with(&root.path))
        {
            findings.push(track_finding(
                track,
                "outside_roots",
                Category::Organization,
                Severity::Notice,
                "Outside library folders",
                "This track has no library folder to pick up future changes in a rescan.",
                Action::Files,
            ));
        }
        if track.vibes.is_empty() {
            findings.push(track_finding(
                track,
                "unassigned",
                Category::Organization,
                Severity::Notice,
                "No vibe assigned",
                "Review the track and assign a vibe if it belongs in one.",
                Action::Vibes,
            ));
        }

        let modified = metadata.modified().ok();
        let changed = metadata.len() != track.file_size
            || modified.is_some_and(|time| unix_millis(time) != track.modified_at);
        if changed {
            let code = format!("file_changed:{}:{modified:?}", metadata.len());
            findings.push(track_finding(track, &code, Category::Analysis, Severity::Warning,
                "File changed since scan", "Rescan before relying on its indexed tags, audio analysis or compatibility checks.", Action::Files));
        } else {
            indexed_current.push(track);
            track_audio(track, evidence, &mut findings);
            file_format(track, &mut findings);
        }
        if artwork::collect(track, file, &mut findings) {
            oversized_artwork.insert(track.id);
        }
    }

    let current: HashMap<TrackId, &Track> = indexed_current
        .iter()
        .copied()
        .map(|track| (track.id, track))
        .collect();
    import_findings(
        evidence,
        hidden,
        &current,
        &oversized_artwork,
        &mut findings,
    );
    metadata::collect(evidence, &indexed_current, &current, &mut findings);
    duplicate_files(&indexed_current, &mut findings);
    vibes(evidence, &mut findings);

    findings.sort_unstable_by(|left, right| {
        right
            .severity
            .cmp(&left.severity)
            .then(left.category.cmp(&right.category))
            .then(left.subject.cmp(&right.subject))
            .then(left.title.cmp(&right.title))
            .then(left.id.cmp(&right.id))
    });
    findings
}

fn track_audio(track: &Track, evidence: &HealthEvidence, findings: &mut Vec<HealthFinding>) {
    if track
        .quality
        .as_ref()
        .is_some_and(|report| report.review == ReviewStatus::ReplaceWanted)
    {
        findings.push(track_finding(
            track,
            "replacement_wanted",
            Category::Audio,
            Severity::Warning,
            "Replacement wanted",
            "You marked this track for replacement.",
            Action::Quality,
        ));
    }
    let current = track.quality.as_ref().filter(|report| {
        report.analyzer_version >= ANALYZER_VERSION && report.analyzed_at >= track.modified_at
    });
    match current {
        Some(report) if report.verdict == QualityVerdict::Unchecked => {
            findings.push(track_finding(
                track,
                "analysis_failed",
                Category::Analysis,
                Severity::Error,
                "Analysis failed",
                report
                    .reason
                    .as_deref()
                    .unwrap_or("Audio analysis did not complete."),
                Action::Analysis,
            ));
        }
        Some(report) => {
            if report.verdict.needs_review() && report.review == ReviewStatus::Unreviewed {
                findings.push(track_finding(
                    track,
                    "spectral_quality",
                    Category::Audio,
                    Severity::Warning,
                    "Review audio quality",
                    report
                        .reason
                        .as_deref()
                        .unwrap_or("Listen and inspect the spectrogram."),
                    Action::Quality,
                ));
            }
            let loudness = evidence.loudness.get(&track.id);
            let waveform_current = evidence
                .waveforms
                .get(&track.id)
                .is_some_and(|&time| time >= track.modified_at);
            if loudness.is_none() || !waveform_current {
                findings.push(track_finding(
                    track,
                    "analysis_incomplete",
                    Category::Analysis,
                    Severity::Notice,
                    "Analysis incomplete",
                    "Run the quality analysis to fill in the missing loudness or waveform results.",
                    Action::Analysis,
                ));
            }
            if let Some(loudness) = loudness.filter(|_| waveform_current) {
                if loudness.clipped_runs > 0 {
                    findings.push(track_finding(
                        track,
                        "clipping",
                        Category::Audio,
                        Severity::Warning,
                        "Clipped samples",
                        format!("{} run(s) at full scale.", loudness.clipped_runs),
                        Action::Quality,
                    ));
                }
                if loudness.integrated_lufs.is_none() {
                    findings.push(track_finding(
                        track,
                        "no_loudness",
                        Category::Audio,
                        Severity::Notice,
                        "No measurable loudness",
                        "The track may be silent or too quiet for the loudness measurement.",
                        Action::Quality,
                    ));
                } else if loudness.leading_silence_ms >= 500 {
                    findings.push(track_finding(
                        track,
                        "leading_silence",
                        Category::Audio,
                        Severity::Notice,
                        "Leading silence",
                        format!("{} ms before audible audio.", loudness.leading_silence_ms),
                        Action::Quality,
                    ));
                }
            }
        }
        None if track.quality.is_some() => findings.push(track_finding(
            track,
            "analysis_stale",
            Category::Analysis,
            Severity::Notice,
            "Analysis out of date",
            "The existing analysis is older than this file or the current analyzer.",
            Action::Analysis,
        )),
        None => findings.push(track_finding(
            track,
            "analysis_missing",
            Category::Analysis,
            Severity::Notice,
            "No quality analysis",
            "Run the quality analysis to check this file.",
            Action::Analysis,
        )),
    }

    if let Some(check) = evidence.integrity.get(&track.id)
        && check.file_modified_at == track.modified_at
        && !check.clean
    {
        let (severity, title) = if check.edge_only {
            (Severity::Notice, "Decoder errors at file edges")
        } else {
            (Severity::Error, "Audio decode errors")
        };
        let code = format!(
            "decode_errors:{}:{}",
            check.ffmpeg_version, check.diagnostics
        );
        findings.push(track_finding(
            track,
            &code,
            Category::Audio,
            severity,
            title,
            format!(
                "The integrity check reported {} error(s).",
                check.error_count
            ),
            Action::Quality,
        ));
    }
    let mut checks = Vec::new();
    if evidence
        .integrity
        .get(&track.id)
        .is_none_or(|check| check.file_modified_at != track.modified_at)
    {
        checks.push("decode integrity");
    }
    if evidence.pending_import.contains(&track.id) {
        checks.push("DJ import compatibility");
    }
    if !checks.is_empty() {
        findings.push(track_finding(
            track,
            "pending_checks",
            Category::Analysis,
            Severity::Notice,
            "Checks pending",
            format!("Run or update checks for {}.", checks.join(" and ")),
            Action::Analysis,
        ));
    }
}

fn file_format(track: &Track, findings: &mut Vec<HealthFinding>) {
    let extension = Path::new(&track.path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    if !is_audio_extension(extension) {
        findings.push(track_finding(
            track,
            "unrecognized_extension",
            Category::Files,
            Severity::Warning,
            "Unrecognized extension",
            "Overtone does not index this filename extension on a folder scan.",
            Action::Files,
        ));
    }
    if matches!(
        track.properties.format,
        Some(AudioFormat::Opus | AudioFormat::Vorbis | AudioFormat::Other)
    ) {
        findings.push(track_finding(
            track,
            "limited_dj_format",
            Category::Compatibility,
            Severity::Warning,
            "Limited DJ format support",
            "Check support in your DJ app or player before exporting or syncing.",
            Action::Sync,
        ));
    }
}

fn import_findings(
    evidence: &HealthEvidence,
    hidden: &[ImportIssue],
    present: &HashMap<TrackId, &Track>,
    oversized_artwork: &HashSet<TrackId>,
    findings: &mut Vec<HealthFinding>,
) {
    for check in &evidence.import_findings {
        let Some(track) = present.get(&check.track_id) else {
            continue;
        };
        if evidence.pending_import.contains(&track.id) {
            continue;
        }
        for issue in &check.findings {
            if hidden.contains(&issue.issue) {
                continue;
            }
            let (category, action) = match issue.issue {
                ImportIssue::WrongExtension => (Category::Files, Action::Sync),
                ImportIssue::LargeArtwork => (Category::Artwork, Action::Artwork),
                _ => (Category::Compatibility, Action::Sync),
            };
            if issue.issue == ImportIssue::LargeArtwork && oversized_artwork.contains(&track.id) {
                continue;
            }
            let severity = match issue.issue.severity() {
                ImportSeverity::Caution => Severity::Warning,
                ImportSeverity::Problem => Severity::Error,
            };
            findings.push(track_finding(
                track,
                issue.issue.as_str(),
                category,
                severity,
                issue.issue.label(),
                &issue.detail,
                action,
            ));
        }
    }
}

fn duplicate_files(tracks: &[&Track], findings: &mut Vec<HealthFinding>) {
    let mut groups: HashMap<&str, Vec<&Track>> = HashMap::new();
    for &track in tracks {
        if let Some(hash) = track.audio_hash.as_deref() {
            groups.entry(hash).or_default().push(track);
        }
    }
    for (hash, group) in groups.into_iter().filter(|(_, group)| group.len() > 1) {
        let detail = format!(
            "{} indexed files have this same audio payload.",
            group.len()
        );
        for track in group {
            findings.push(track_finding(
                track,
                &format!("duplicate:{hash}"),
                Category::Files,
                Severity::Notice,
                "Duplicate audio payload",
                &detail,
                Action::Duplicates,
            ));
        }
    }
}

fn vibes(evidence: &HealthEvidence, findings: &mut Vec<HealthFinding>) {
    let vibes_by_id: HashMap<_, _> = evidence.vibes.iter().map(|vibe| (vibe.id, vibe)).collect();
    let all_paths: HashSet<_> = evidence.vibes.iter().map(|vibe| vibe.path.slug()).collect();
    let mut occupied_paths = HashSet::new();
    for track in &evidence.tracks {
        for id in &track.vibes {
            if let Some(vibe) = vibes_by_id.get(id) {
                occupied_paths.insert(vibe.path.slug());
                occupied_paths.extend(
                    vibe.path
                        .ancestors()
                        .iter()
                        .map(overtone_model::VibePath::slug),
                );
            }
        }
    }
    for vibe in &evidence.vibes {
        if !occupied_paths.contains(&vibe.path.slug()) {
            findings.push(vibe_finding(
                vibe,
                "empty_vibe",
                "Empty vibe",
                "This vibe branch has no indexed tracks.",
            ));
        }
        if let Some(parent) = vibe.path.parent()
            && !all_paths.contains(&parent.slug())
        {
            findings.push(vibe_finding(
                vibe,
                "orphan_vibe",
                "Missing parent vibe",
                "This nested vibe has no parent in the library.",
            ));
        }
    }
}

fn missing_finding(track: &Track, detail: &str) -> HealthFinding {
    track_finding(
        track,
        "missing_file",
        Category::Files,
        Severity::Error,
        "Missing file",
        detail,
        Action::Files,
    )
}

fn unavailable_finding(track: &Track, error: &std::io::Error) -> HealthFinding {
    track_finding(
        track,
        "inaccessible_file",
        Category::Files,
        Severity::Error,
        "File unavailable",
        error.to_string(),
        Action::Files,
    )
}

fn track_finding(
    track: &Track,
    code: &str,
    category: Category,
    severity: Severity,
    title: &str,
    detail: impl Into<String>,
    action: Action,
) -> HealthFinding {
    let detail = detail.into();
    let subject = track
        .tags
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .or_else(|| {
            Path::new(&track.path)
                .file_name()
                .and_then(|value| value.to_str())
        })
        .unwrap_or(&track.path);
    let file_dependent = matches!(
        category,
        Category::Audio | Category::Artwork | Category::Analysis | Category::Compatibility
    ) || action == Action::Sync;
    let version = file_dependent.then_some((
        track.audio_hash.as_deref(),
        track.file_size,
        track.modified_at,
    ));
    HealthFinding {
        id: finding_id(
            &format!("track:{}", track.id.0),
            code,
            &track.path,
            title,
            &detail,
            version,
        ),
        category,
        severity,
        title: title.into(),
        detail,
        subject: subject.into(),
        path: Some(track.path.clone()),
        track_id: Some(track.id),
        vibe_id: None,
        action,
        dismissed: false,
    }
}

fn vibe_finding(vibe: &Vibe, code: &str, title: &str, detail: &str) -> HealthFinding {
    let subject = vibe.path.to_string();
    HealthFinding {
        id: finding_id(
            &format!("vibe:{}:{}", vibe.id.0, vibe.created_at),
            code,
            &subject,
            title,
            detail,
            None,
        ),
        category: Category::Organization,
        severity: Severity::Notice,
        title: title.into(),
        detail: detail.into(),
        subject,
        path: None,
        track_id: None,
        vibe_id: Some(vibe.id),
        action: Action::Vibes,
        dismissed: false,
    }
}

fn finding_id(
    entity: &str,
    code: &str,
    path: &str,
    title: &str,
    detail: &str,
    file_version: Option<(Option<&str>, u64, i64)>,
) -> String {
    let data = serde_json::to_vec(&(entity, code, path, title, detail, file_version))
        .expect("finding evidence serializes");
    blake3::hash(&data).to_hex().to_string()
}

fn effective_field<'a>(
    evidence: &'a HealthEvidence,
    track: &'a Track,
    field: MetadataField,
) -> Option<&'a str> {
    evidence
        .overrides
        .get(&track.id)
        .and_then(|values| values.iter().find(|(key, _)| *key == field))
        .map_or_else(
            || match field {
                MetadataField::Artist => track.tags.artist.as_deref(),
                MetadataField::Title => track.tags.title.as_deref(),
                _ => None,
            },
            |(_, value)| value.as_deref(),
        )
}
