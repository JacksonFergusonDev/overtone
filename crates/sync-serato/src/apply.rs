//! Turns a [`SeratoSyncPlan`] into a journaled write.
//!
//! [`write_set`] says which files change, in which order, and what each held
//! when the plan was made. [`overtone_fs::journal`] checks that they still
//! hold it, backs them up, and makes the changes, so an interrupted sync can
//! be finished later. Checking that Serato is closed is up to the caller.
//!
//! The backup holds everything under the root crate and `neworder.pref`, not
//! only what the plan changes, so it is enough to put Overtone's crates back
//! the way they were (see [`crate::restore`]).

use std::path::PathBuf;

use overtone_fs::Digest;
use overtone_fs::journal::{FileRole, NewContent, WriteFile, WriteSet};
use serde::Serialize;
use ts_rs::TS;

use crate::SeratoError;
use crate::paths::subcrates_dir;
use crate::plan::{FileAction, NEWORDER_FILE, SeratoSyncPlan};

/// [`WriteSet::kind`] of crate files.
pub const WRITE_KIND: &str = "serato";

/// What a sync did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, TS)]
#[ts(export, rename = "SeratoApplyReport")]
pub struct ApplyReport {
    /// Folder holding the backups, when anything changed.
    pub backup_dir: Option<PathBuf>,
    pub created: Vec<String>,
    pub updated: Vec<String>,
    pub deleted: Vec<String>,
    pub unchanged: usize,
    /// Block crates left as Serato has them until their order is chosen.
    pub held: Vec<String>,
    pub neworder_written: bool,
}

/// The write that carries out `plan`, and the report for when it's done
/// (without its backup folder). `None` for the write when nothing changes.
///
/// New and changed crates come first, then `neworder.pref`, then deletions.
/// Whatever the write had reached when it stopped, planning again finds the
/// rest: every crate file is either the old or the new one.
pub fn write_set(plan: &SeratoSyncPlan) -> Result<(Option<WriteSet>, ApplyReport), SeratoError> {
    let crates_dir = subcrates_dir(&plan.serato_dir);
    let mut report = ApplyReport::default();
    let mut files = Vec::new();
    let mut steps = Vec::new();
    let mut deletions = Vec::new();
    for file in &plan.files {
        let mut role = FileRole::Tracked;
        match &file.action {
            FileAction::Unchanged => {
                report.unchanged += 1;
                role = FileRole::BackupOnly;
            }
            FileAction::Held => {
                report.held.push(file.filename.clone());
                role = FileRole::BackupOnly;
            }
            FileAction::Create { .. } | FileAction::Update { .. } => {
                let bytes = file.new_bytes.clone().ok_or_else(|| {
                    SeratoError::StalePlan(format!(
                        "plan for {} has no content; plan again before applying",
                        file.filename
                    ))
                })?;
                steps.push((files.len(), NewContent::Bytes(bytes)));
                if matches!(file.action, FileAction::Create { .. }) {
                    report.created.push(file.filename.clone());
                } else {
                    report.updated.push(file.filename.clone());
                }
            }
            FileAction::Delete { .. } => {
                deletions.push((files.len(), NewContent::Absent));
                report.deleted.push(file.filename.clone());
            }
        }
        files.push(WriteFile {
            path: crates_dir.join(&file.filename),
            backup_name: file.filename.clone(),
            expected: file.original.as_deref().map(Digest::of_bytes),
            role,
        });
    }
    if plan.neworder.exists {
        let changed = plan.neworder.new_bytes.clone();
        report.neworder_written = changed.is_some();
        files.push(WriteFile {
            path: plan.serato_dir.join(NEWORDER_FILE),
            backup_name: NEWORDER_FILE.to_owned(),
            expected: plan.neworder.original.as_deref().map(Digest::of_bytes),
            role: if changed.is_some() {
                FileRole::Tracked
            } else {
                FileRole::BackupOnly
            },
        });
        steps.extend(changed.map(|bytes| (files.len() - 1, NewContent::Bytes(bytes))));
    }
    steps.append(&mut deletions);
    let set = (!steps.is_empty()).then(|| WriteSet {
        kind: WRITE_KIND.to_owned(),
        target: plan.serato_dir.clone(),
        details: serde_json::Value::Null,
        files,
        steps,
        always_back_up: true,
    });
    Ok((set, report))
}

#[cfg(test)]
#[path = "apply_tests.rs"]
mod tests;
