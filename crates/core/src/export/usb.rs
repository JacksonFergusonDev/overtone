//! Incremental player exports. Each destination has one manifest, shared by
//! every profile targeting that folder. Only verified, previously recorded
//! files can be updated in place.

mod device_library;
mod manifest;
mod plan;
mod profiles;

pub use plan::{UsbAction, UsbEntry, UsbPlan, preview};
pub use profiles::{UsbLayout, UsbProfile, delete_profile, profiles, save_profile};

use std::fs::{self, File};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use overtone_ffmpeg::Ffmpeg;
use overtone_fs::{self as guarded_fs, FsError, ProtectedRoots};
use overtone_library::Library;
use overtone_model::{TrackId, VibeId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{Caps, ExportFailure, ExportProgress, ExportReport, ExportedFile};
use crate::CoreError;
use manifest::{Manifest, Record, digest, ensure_directory, observe, refusal};
use plan::{Change, Prepared, prepare};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct UsbSelection {
    pub vibe_id: Option<VibeId>,
    pub track_ids: Vec<TrackId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct UsbReport {
    pub tracks: ExportReport,
    pub unchanged: usize,
    pub playlist_written: bool,
    pub playlist_error: Option<String>,
    #[serde(default)]
    pub device_library_written: bool,
    #[serde(default)]
    pub anlz_written: usize,
    #[serde(default)]
    pub device_library_error: Option<String>,
}

/// Rechecks the drive, sources and export settings before writing. Pass a
/// preview token to require the same plan the user reviewed.
pub fn export(
    library: &Library,
    profile: &UsbProfile,
    selection: &UsbSelection,
    token: Option<&str>,
    roots: &ProtectedRoots,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(ExportProgress),
) -> Result<UsbReport, CoreError> {
    let root = manifest::destination_root(library, profile, roots)?;
    let (_lock, root_id) = manifest::lock(&root, roots)?;
    let Prepared {
        view,
        changes,
        playlist,
        device_library,
        mut manifest,
    } = prepare(library, profile, selection, &root)?;
    if manifest.root_id != root_id {
        return Err(refusal("The destination drive changed before export."));
    }
    if token.is_some_and(|token| token != view.token) {
        return Err(refusal(
            "The export changed since the preview. Check it again.",
        ));
    }
    if !view.problems.is_empty() {
        return Err(refusal(view.problems.join(" ")));
    }
    manifest.reconcile(&root, roots)?;
    let skipped = view
        .entries
        .iter()
        .filter(|entry| {
            matches!(
                entry.action,
                UsbAction::Missing | UsbAction::Conflict | UsbAction::Skipped
            )
        })
        .filter_map(|entry| {
            Some(ExportFailure {
                track_id: entry.track_id?,
                message: entry.message.clone(),
            })
        })
        .collect();
    let mut report = UsbReport {
        tracks: ExportReport {
            exported: Vec::new(),
            failures: Vec::new(),
            skipped,
            cancelled: false,
        },
        unchanged: view
            .entries
            .iter()
            .filter(|entry| entry.action == UsbAction::Unchanged)
            .count(),
        playlist_written: false,
        playlist_error: view
            .playlist
            .filter(|entry| entry.action == UsbAction::Conflict)
            .map(|entry| entry.message),
        device_library_written: false,
        anlz_written: 0,
        device_library_error: view
            .device_library
            .filter(|entry| entry.action == UsbAction::Conflict)
            .map(|entry| entry.message),
    };

    if !changes.is_empty() {
        let ffmpeg = Ffmpeg::locate()?;
        let caps = Caps::detect(&ffmpeg)?;
        let total = u32::try_from(changes.len()).unwrap_or(u32::MAX);
        for (index, change) in changes.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let track_id = change.job.track;
            let result = write_track(&root, &mut manifest, roots, &change, &ffmpeg, &caps, cancel);
            if cancel.load(Ordering::Relaxed) && result.is_err() {
                break;
            }
            match result {
                Ok(()) => report.tracks.exported.push(ExportedFile {
                    track_id,
                    path: change.job.dest.display().to_string(),
                }),
                Err(err) => {
                    report.tracks.failures.push(ExportFailure {
                        track_id,
                        message: err.to_string(),
                    });
                    // An I/O failure after journaling may have left a pending write.
                    // Keep the journal intact for the next run.
                    if manifest.has_pending() {
                        break;
                    }
                }
            }
            on_progress(ExportProgress {
                done: u32::try_from(index + 1).unwrap_or(u32::MAX),
                total,
                track_id,
            });
        }
    }
    report.tracks.cancelled = cancel.load(Ordering::Relaxed);
    if !report.tracks.cancelled
        && report.tracks.failures.is_empty()
        && let Some(playlist) = playlist
    {
        let result = install(
            &root,
            &mut manifest,
            roots,
            playlist.record,
            playlist.expected.as_deref(),
            |path| fs::write(path, playlist.contents).map_err(|err| FsError::io(path, err).into()),
        );
        match result {
            Ok(()) => report.playlist_written = true,
            Err(err) => report.playlist_error = Some(err.to_string()),
        }
    }
    if !report.tracks.cancelled
        && report.tracks.failures.is_empty()
        && let Some(dl_plan) = device_library
    {
        let outcome = device_library::write_device_library(
            library,
            &root,
            &mut manifest,
            &dl_plan,
            roots,
            cancel,
        );
        report.anlz_written = outcome.anlz_written;
        report.device_library_written = outcome.pdb_written;
        if let Some(err) = outcome.error {
            report.device_library_error = Some(err);
        }
        report.tracks.cancelled = cancel.load(Ordering::Relaxed);
    }
    Ok(report)
}

fn write_track(
    root: &Path,
    manifest: &mut Manifest,
    roots: &ProtectedRoots,
    change: &Change,
    ffmpeg: &Ffmpeg,
    caps: &Caps,
    cancel: &AtomicBool,
) -> Result<(), CoreError> {
    let job = &change.job;
    install(
        root,
        manifest,
        roots,
        change.record.clone(),
        change.expected.as_deref(),
        |temp| {
            super::render(ffmpeg, caps, roots, job, temp, cancel)?;
            if cancel.load(Ordering::Relaxed) {
                return Err(refusal("Export cancelled."));
            }
            if digest(&job.source)? != change.source_hash {
                return Err(refusal(format!(
                    "The source changed during export: {}",
                    job.source.display()
                )));
            }
            Ok(())
        },
    )
}

/// Stage and verify before publishing. A pending record is durable before
/// the rename, so a restart can tell which bytes landed even if the drive
/// was pulled before the final manifest update.
fn install(
    root: &Path,
    manifest: &mut Manifest,
    roots: &ProtectedRoots,
    mut record: Record,
    expected: Option<&str>,
    fill: impl FnOnce(&Path) -> Result<(), CoreError>,
) -> Result<(), CoreError> {
    manifest.check_root(root)?;
    let dest = root.join(&record.path);
    roots.check(&dest)?;
    let parent = dest.parent().expect("relative file has a parent");
    ensure_directory(root, parent, Some(roots))?;
    if observe(root, &record.path)?.as_deref() != expected {
        return Err(FsError::Changed { path: dest }.into());
    }
    let write = |temp: &Path, record: &mut Record| -> Result<(), CoreError> {
        fill(temp)?;
        File::open(temp)
            .and_then(|file| file.sync_all())
            .map_err(|err| FsError::io(temp, err))?;
        record.content = digest(temp)?;
        if observe(root, &record.path)?.as_deref() != expected {
            return Err(FsError::Changed { path: dest.clone() }.into());
        }
        Ok(())
    };
    if expected.is_some() {
        let temp = tempfile::Builder::new()
            .prefix(".overtone-usb-")
            .suffix(".tmp")
            .tempfile_in(parent)
            .map_err(|err| FsError::io(parent, err))?;
        let permissions = fs::metadata(&dest)
            .map_err(|err| FsError::io(&dest, err))?
            .permissions();
        fs::set_permissions(temp.path(), permissions)
            .map_err(|err| FsError::io(temp.path(), err))?;
        write(temp.path(), &mut record)?;
        manifest.begin(root, roots, record.clone(), expected)?;
        if observe(root, &record.path)?.as_deref() != expected {
            return Err(FsError::Changed { path: dest }.into());
        }
        temp.persist(&dest)
            .map_err(|err| FsError::io(&dest, err.error))?;
        if let Ok(folder) = File::open(parent) {
            let _ = folder.sync_all();
        }
    } else {
        let mut error = None;
        guarded_fs::create_new_via_temp(roots, &dest, |temp| {
            write(temp, &mut record)
                .and_then(|()| manifest.begin(root, roots, record.clone(), expected))
                .map_err(|err| {
                    error = Some(err);
                    FsError::Changed { path: dest.clone() }
                })
        })
        .map_err(|err| error.unwrap_or_else(|| err.into()))?;
    }
    if observe(root, &record.path)?.as_deref() != Some(&record.content) {
        return Err(refusal(format!(
            "The written file failed read-back verification: {}",
            dest.display()
        )));
    }
    manifest.finish(root, roots)
}

#[cfg(test)]
mod tests;
