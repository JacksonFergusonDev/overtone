//! Structural import checks across the library, and repaired copies.
//!
//! The check itself is in `overtone_audio::import_check`. It only reads
//! headers, so scans run it on every new or changed file. Repairs write a
//! verified copy next to the original and record it as a conversion
//! waiting for relocation: the original stays the track in Overtone and in
//! the DJ apps until relocation moves them in lockstep, and scans skip the
//! copy meanwhile.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use overtone_audio::import_check::repair::{RepairPlan, plan_repair, write_repair};
use overtone_audio::import_check::{CHECKER_VERSION, check_file};
use overtone_fs::ProtectedRoots;
use overtone_library::Library;
use overtone_model::{ImportCheck, ImportIssue, TrackId, UnixMillis};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;

const SAVE_BATCH: usize = 500;

/// Whether to show the [`ImportIssue::AmbiguousFirstFrame`] caution. Off
/// by default: it fires on most FFmpeg-encoded MP3s and doesn't stop an
/// import, so it would bury the findings that matter. The finding is
/// always stored, so turning this on needs no rescan.
pub const SETTING_SHOW_INFO_FRAME: &str = "import_check.show_info_frame";

/// Findings that are stored but hidden unless the user opts in.
pub const OPT_IN_ISSUES: &[ImportIssue] = &[ImportIssue::AmbiguousFirstFrame];

/// Whether the opt-in Info-frame caution is shown.
pub fn shows_info_frame(library: &Library) -> Result<bool, CoreError> {
    Ok(library
        .setting::<bool>(SETTING_SHOW_INFO_FRAME)?
        .unwrap_or(false))
}

pub fn set_shows_info_frame(library: &Library, show: bool) -> Result<(), CoreError> {
    library.set_setting(SETTING_SHOW_INFO_FRAME, &show)?;
    Ok(())
}

/// The issues hidden under the current settings.
pub fn hidden_issues(library: &Library) -> Result<Vec<ImportIssue>, CoreError> {
    Ok(if shows_info_frame(library)? {
        Vec::new()
    } else {
        OPT_IN_ISSUES.to_vec()
    })
}

/// Drops findings of the `hidden` issues from `check`.
pub fn hide_findings(check: &mut ImportCheck, hidden: &[ImportIssue]) {
    check.findings.retain(|f| !hidden.contains(&f.issue));
}

/// One track's stored check, with hidden findings removed.
pub fn visible_check(library: &Library, id: TrackId) -> Result<Option<ImportCheck>, CoreError> {
    let hidden = hidden_issues(library)?;
    Ok(library.import_check(id)?.map(|mut check| {
        hide_findings(&mut check, &hidden);
        check
    }))
}

fn now_millis() -> UnixMillis {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX)
}

/// Summary of a check run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ImportCheckReport {
    pub checked: u32,
    /// Tracks with at least one finding.
    pub with_findings: u32,
    /// Tracks with a finding likely to stop an import.
    pub with_problems: u32,
    /// Files that couldn't be read at all, with the reason.
    pub failed: Vec<(TrackId, String)>,
    pub elapsed_ms: u64,
}

/// Checks every present track that was never checked, changed on disk
/// since, or was checked by an older version of the rules.
pub fn check_pending(library: &mut Library) -> Result<ImportCheckReport, CoreError> {
    let ids = library.tracks_needing_import_check(CHECKER_VERSION)?;
    check_tracks(library, &ids)
}

/// Checks `ids` in parallel and saves the results.
pub fn check_tracks(
    library: &mut Library,
    ids: &[TrackId],
) -> Result<ImportCheckReport, CoreError> {
    let started = Instant::now();
    let jobs: Vec<(TrackId, PathBuf, UnixMillis)> = ids
        .iter()
        .map(|&id| {
            let track = library.track(id)?;
            Ok((id, PathBuf::from(track.path), track.modified_at))
        })
        .collect::<Result<_, CoreError>>()?;
    let hidden = hidden_issues(library)?;
    let mut report = ImportCheckReport::default();
    for batch in jobs.chunks(SAVE_BATCH) {
        let results: Vec<Result<ImportCheck, (TrackId, String)>> = batch
            .par_iter()
            .map(|(id, path, modified)| {
                check_file(path)
                    .map(|findings| ImportCheck {
                        track_id: *id,
                        findings,
                        file_modified_at: *modified,
                        checker_version: CHECKER_VERSION,
                        checked_at: now_millis(),
                    })
                    .map_err(|err| (*id, err.to_string()))
            })
            .collect();
        let mut checks = Vec::with_capacity(results.len());
        for result in results {
            match result {
                Ok(check) => {
                    report.checked += 1;
                    report.with_findings +=
                        u32::from(check.findings.iter().any(|f| !hidden.contains(&f.issue)));
                    report.with_problems += u32::from(check.has_problems());
                    checks.push(check);
                }
                Err(failure) => report.failed.push(failure),
            }
        }
        library.save_import_checks(&checks)?;
    }
    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

/// Tracks in at least one vibe (so they will be synced to DJ apps) whose
/// latest check found something, for a warning before a sync.
pub fn sync_preflight(library: &Library) -> Result<Vec<ImportCheck>, CoreError> {
    let in_vibes: HashSet<TrackId> = library
        .tracks()?
        .into_iter()
        .filter(|t| !t.vibes.is_empty())
        .map(|t| t.id)
        .collect();
    let hidden = hidden_issues(library)?;
    Ok(library
        .import_checks_with_findings()?
        .into_iter()
        .filter(|check| in_vibes.contains(&check.track_id))
        .filter_map(|mut check| {
            hide_findings(&mut check, &hidden);
            (!check.findings.is_empty()).then_some(check)
        })
        .collect())
}

/// One track's planned repair, for previews.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct RepairPreview {
    pub track_id: TrackId,
    pub source: String,
    pub output: String,
    pub fixes: Vec<ImportIssue>,
    /// What the copy leaves out, such as ID3 frame IDs or "APE tag".
    pub dropped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct RepairSkip {
    pub track_id: TrackId,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct RepairReport {
    /// What was (or, in a preview, would be) repaired.
    pub planned: Vec<RepairPreview>,
    /// Tracks repaired and verified, in a run that writes.
    pub repaired: Vec<TrackId>,
    pub skipped: Vec<RepairSkip>,
    pub failures: Vec<RepairSkip>,
    pub written: bool,
}

fn preview(track_id: TrackId, plan: &RepairPlan) -> RepairPreview {
    RepairPreview {
        track_id,
        source: plan.source.clone(),
        output: plan.output.clone(),
        fixes: plan.fixes.clone(),
        dropped: plan.dropped.clone(),
    }
}

/// Plans, and with `write` makes, repaired copies of `ids` (or of every
/// track whose stored check has a repairable finding). Each copy is
/// recorded as a conversion waiting for relocation.
pub fn repair_tracks(
    library: &mut Library,
    ids: Option<&[TrackId]>,
    write: bool,
    roots: &ProtectedRoots,
) -> Result<RepairReport, CoreError> {
    let ids: Vec<TrackId> = match ids {
        Some(ids) => ids.to_vec(),
        None => library
            .import_checks_with_findings()?
            .into_iter()
            .filter(|c| c.findings.iter().any(|f| f.repairable))
            .map(|c| c.track_id)
            .collect(),
    };
    let mut report = RepairReport {
        written: write,
        ..RepairReport::default()
    };
    for id in ids {
        let track = library.track(id)?;
        let skip = |reason: &str| RepairSkip {
            track_id: id,
            reason: reason.to_owned(),
        };
        if track.missing_since.is_some() {
            report.skipped.push(skip("the file is missing"));
            continue;
        }
        if library.pending_conversion(id)?.is_some() {
            report.skipped.push(skip(
                "a converted or repaired copy is already waiting for relocation",
            ));
            continue;
        }
        let plan = match plan_repair(std::path::Path::new(&track.path)) {
            Ok(Some(plan)) => plan,
            Ok(None) => {
                report.skipped.push(skip("nothing repairable was found"));
                continue;
            }
            Err(err) => {
                report.failures.push(skip(&err.to_string()));
                continue;
            }
        };
        report.planned.push(preview(id, &plan));
        if !write {
            continue;
        }
        match write_repair(roots, &plan) {
            Ok(()) => {
                library.record_conversion(
                    id,
                    &plan.output,
                    &plan.extension,
                    &plan.dropped,
                    &[],
                    0,
                )?;
                report.repaired.push(id);
            }
            Err(err) => report.failures.push(skip(&err.to_string())),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use overtone_testkit::{Fixture, Signal, TempLibrary};

    use super::*;
    use overtone_model::ImportFinding;

    #[test]
    fn the_info_frame_caution_is_hidden_until_turned_on() {
        let library = Library::open_in_memory().expect("open");
        let finding = |issue| ImportFinding {
            issue,
            detail: String::new(),
            repairable: false,
        };
        let mut check = ImportCheck {
            track_id: TrackId(1),
            findings: vec![
                finding(ImportIssue::AmbiguousFirstFrame),
                finding(ImportIssue::ApeTag),
            ],
            file_modified_at: 0,
            checker_version: CHECKER_VERSION,
            checked_at: 0,
        };
        assert!(!shows_info_frame(&library).expect("default"));
        hide_findings(&mut check, &hidden_issues(&library).expect("hidden"));
        assert_eq!(check.findings, [finding(ImportIssue::ApeTag)]);

        set_shows_info_frame(&library, true).expect("set");
        assert!(hidden_issues(&library).expect("hidden").is_empty());
    }

    #[test]
    fn scans_check_files_and_repairs_wait_for_relocation() {
        let mut temp = TempLibrary::new();
        temp.add_fixture("clean", &Signal::cd(16_000.0), Fixture::Flac { bits: 16 });
        let flac = temp.add_fixture("tagged", &Signal::cd(16_000.0), Fixture::Flac { bits: 16 });
        let mut bytes = b"ID3\x03\x00\x00\x00\x00\x00\x10".to_vec();
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&std::fs::read(&flac).expect("read"));
        std::fs::write(&flac, bytes).expect("write");

        let music = temp.music_dir();
        let library = &mut temp.library;
        crate::scan::add_root(library, &music).expect("root");
        let report = crate::scan::scan_library(library, &|_| {}).expect("scan");
        assert_eq!(report.import.with_problems, 1);
        let tagged = library
            .track_by_path(&flac.canonicalize().expect("canonical").to_string_lossy())
            .expect("lookup")
            .expect("tagged");
        assert_eq!(
            library.tracks_with_import_problems().expect("problems"),
            [tagged.id]
        );

        let preview = repair_tracks(library, None, false, &ProtectedRoots::none()).expect("plan");
        assert_eq!(preview.planned.len(), 1);
        assert!(preview.repaired.is_empty());
        let done = repair_tracks(library, None, true, &ProtectedRoots::none()).expect("repair");
        assert_eq!(done.repaired, [tagged.id]);
        let pending = library
            .pending_conversion(tagged.id)
            .expect("pending")
            .expect("recorded");
        assert!(pending.output_path.ends_with("tagged (repaired).flac"));

        // The repaired copy isn't a new track, and a second repair waits.
        let rescan = crate::scan::scan_library(library, &|_| {}).expect("rescan");
        assert_eq!(rescan.added, 0);
        let again = repair_tracks(library, Some(&[tagged.id]), true, &ProtectedRoots::none())
            .expect("again");
        assert_eq!(again.skipped.len(), 1);
    }
}
