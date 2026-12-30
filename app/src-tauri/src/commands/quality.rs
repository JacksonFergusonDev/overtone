//! Quality audit, reviews, waveforms, and spectrogram images.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use overtone_audio::analysis::{ANALYZER_VERSION, SpectrogramOptions, Waveform};
use overtone_core::audit::{self, AuditOptions, AuditProgress, AuditReport};
use overtone_core::library::Library;
use overtone_core::model::{
    QualityReport, QualityVerdict, ReviewStatus, Track, TrackForensics, TrackId,
};
use overtone_core::{CoreError, tags};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, Runtime, State};

use super::join_error;
use crate::error::CommandError;
use crate::ipc::{SpectrogramImage, WaveformPeaks};
use crate::state::AppState;

pub fn mark_review(
    state: &AppState,
    track_id: TrackId,
    review: ReviewStatus,
) -> Result<Track, CommandError> {
    state.with_library(|library| {
        library.transaction(|library| {
            library.set_review(track_id, review)?;
            overtone_companion::outbox::record_track_op(library, track_id, |remote_track_id| {
                overtone_companion::CompanionOp::SetReview {
                    remote_track_id,
                    review,
                }
            })?;
            Ok(library.track(track_id)?)
        })
    })
}

pub fn waveform_peaks(
    state: &AppState,
    track_id: TrackId,
) -> Result<Option<WaveformPeaks>, CommandError> {
    if let Some(local) = state.with_library(|library| {
        Ok(library
            .waveform(track_id)?
            .and_then(|stored| Waveform::decode(&stored.data))
            .map(|waveform| WaveformPeaks {
                buckets: waveform.buckets,
            }))
    })? {
        return Ok(Some(local));
    }

    // If this is a companion track without a cached waveform yet, fetch it on demand.
    let remote = state.with_library(|library| {
        let Some(ct) = library.companion_track_by_local_id(track_id)? else {
            return Ok(None);
        };
        let Some(host) = library.companion_host(&ct.host_id)? else {
            return Ok(None);
        };
        Ok(Some((host, ct.remote_track_id)))
    })?;
    let Some((host, remote_track_id)) = remote else {
        return Ok(None);
    };
    let client = overtone_companion::CompanionClient::new(&host.base_url, &host.token);
    // An error, not "no waveform": the desktop may answer next time.
    let Some(bytes) = client
        .fetch_waveform(remote_track_id)
        .map_err(|err| CommandError::io(format!("couldn't fetch the waveform: {err}")))?
    else {
        return Ok(None);
    };
    let _ = state.with_library(|library| {
        library.save_waveform(track_id, ANALYZER_VERSION, &bytes)?;
        Ok(())
    });
    Ok(Waveform::decode(&bytes).map(|waveform| WaveformPeaks {
        buckets: waveform.buckets,
    }))
}

/// Audits `ids` (or every track needing analysis, including a key, when
/// `None`) on its own library connection. Finished tracks are saved even if
/// `cancel` is set.
pub fn run_audit(
    library_path: &Path,
    ids: Option<Vec<TrackId>>,
    cancel: Arc<AtomicBool>,
    on_progress: &(dyn Fn(AuditProgress) + Sync),
) -> Result<AuditReport, CommandError> {
    let mut library = Library::open(library_path).map_err(CoreError::from)?;
    let ids = match ids {
        Some(ids) => ids,
        None => audit::pending_ids(&library)?,
    };
    let options = AuditOptions {
        cancel: Some(cancel),
        ..AuditOptions::default()
    };
    Ok(audit::audit_tracks_with(
        &mut library,
        &ids,
        options,
        on_progress,
    )?)
}

/// Bump when the PNG a given file produces changes (palette, level scale,
/// axis mapping, dimensions), so cached images regenerate: old names stop
/// matching and `remove_stale_images` deletes them. Version 2 switched from
/// the magma palette to Spek's SoX palette and Spek's level scale; version 3
/// raised the resolution to 3200 x 1024 for zooming in the track inspector.
const SPECTROGRAM_VERSION: u32 = 3;
const SPECTROGRAM_WIDTH: u32 = 3200;
const SPECTROGRAM_HEIGHT: u32 = 1024;

fn cache_name(track_id: TrackId, log: bool, modified: i64, version: u32) -> String {
    let axis = if log { "log" } else { "lin" };
    format!(
        "{}-{axis}-{modified}-{version}-s{SPECTROGRAM_VERSION}.png",
        track_id.0
    )
}

/// Deletes cached spectrograms of `track_id` other than the current
/// linear and logarithmic ones.
fn remove_stale_images(cache_dir: &Path, track_id: TrackId, modified: i64) {
    let keep = [false, true].map(|log| cache_name(track_id, log, modified, ANALYZER_VERSION));
    let prefix = format!("{}-", track_id.0);
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&prefix)
            && Path::new(&name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            && !name.ends_with(".partial.png")
            && !keep.contains(&name)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Returns the spectrogram PNG for a track, rendering it unless a cached one
/// matches the file's modification time and the analyzer version. Tracks that
/// already have a quality verdict use the parallel spectrogram-only renderer;
/// tracks without a report run a full single-track analysis and save their
/// report and waveform.
pub fn spectrogram(
    library_path: &Path,
    cache_dir: &Path,
    companion_cache_dir: &Path,
    track_id: TrackId,
    log: bool,
) -> Result<SpectrogramImage, CommandError> {
    let mut library = Library::open(library_path).map_err(CoreError::from)?;
    let track = library.track(track_id).map_err(CoreError::from)?;
    let from_desktop = super::companion::original_audio(library_path, companion_cache_dir, &track)?;
    let audio = from_desktop
        .clone()
        .unwrap_or_else(|| PathBuf::from(&track.path));
    let metadata = std::fs::metadata(&audio)
        .map_err(|err| CommandError::io(format!("couldn't read {}: {err}", audio.display())))?;
    let modified = tags::modified_millis(&metadata);
    std::fs::create_dir_all(cache_dir)
        .map_err(|err| CommandError::io(format!("couldn't create the image cache: {err}")))?;
    let png = cache_dir.join(cache_name(track_id, log, modified, ANALYZER_VERSION));

    let report: QualityReport = if png.exists() {
        match track.quality {
            Some(report) => report,
            None => audit::analyze_one(&mut library, track_id, None)?,
        }
    } else {
        let partial = png.with_extension("partial.png");
        let mut options = SpectrogramOptions::new(partial.clone());
        options.width = SPECTROGRAM_WIDTH;
        options.height = SPECTROGRAM_HEIGHT;
        options.log_frequency = log;
        let report = match track.quality {
            Some(report)
                if from_desktop.is_some()
                    || (report.verdict != QualityVerdict::Unchecked
                        && report.analyzer_version == ANALYZER_VERSION) =>
            {
                // Track already has a current verdict: render the spectrogram
                // directly in parallel without re-running forensics, loudness, or ML.
                audit::render_spectrogram(&audio, &options)?;
                report
            }
            _ => audit::analyze_one(&mut library, track_id, Some(options))?,
        };
        std::fs::rename(&partial, &png)
            .map_err(|err| CommandError::io(format!("couldn't save the spectrogram: {err}")))?;
        report
    };
    remove_stale_images(cache_dir, track_id, modified);
    Ok(SpectrogramImage {
        path: png.display().to_string(),
        report,
        log_frequency: log,
    })
}

#[tauri::command(async)]
pub fn set_review(
    state: State<'_, AppState>,
    track_id: TrackId,
    review: ReviewStatus,
) -> Result<Track, CommandError> {
    mark_review(&state, track_id, review)
}

/// May ask a paired desktop, which can take a minute to give up on.
#[tauri::command]
pub async fn track_waveform<R: Runtime>(
    app: AppHandle<R>,
    track_id: TrackId,
) -> Result<Option<WaveformPeaks>, CommandError> {
    tauri::async_runtime::spawn_blocking(move || waveform_peaks(&app.state::<AppState>(), track_id))
        .await
        .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn audit_tracks(
    state: State<'_, AppState>,
    track_ids: Option<Vec<TrackId>>,
    on_progress: Channel<AuditProgress>,
) -> Result<AuditReport, CommandError> {
    let slot = state.start_job("an audit")?;
    let library_path = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let cancel = slot.cancel_flag();
        // `slot` lives until the audit finishes, then frees the audit slot.
        run_audit(&library_path, track_ids, cancel, &|progress| {
            let _ = on_progress.send(progress);
        })
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub fn cancel_audit(state: State<'_, AppState>) {
    state.cancel_audit();
}

#[tauri::command]
pub async fn render_spectrogram(
    state: State<'_, AppState>,
    track_id: TrackId,
    log: bool,
) -> Result<SpectrogramImage, CommandError> {
    let library_path = state.library_path().to_path_buf();
    let cache_dir = state.spectrogram_dir().to_path_buf();
    let companion_cache_dir = state.companion_cache_dir().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        spectrogram(
            &library_path,
            &cache_dir,
            &companion_cache_dir,
            track_id,
            log,
        )
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Computes on-demand forensic overlay data (Mean + Peak-Hold profile, wall /
/// shelf / Opus boundaries, frame-grid timestamps, padded spans, and per-window
/// model scores) for the track inspector.
pub fn forensics_for_track(
    library_path: &Path,
    companion_cache_dir: &Path,
    track_id: TrackId,
) -> Result<TrackForensics, CommandError> {
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let track = library.track(track_id).map_err(CoreError::from)?;
    let include_model = track
        .quality
        .as_ref()
        .is_some_and(|q| q.model.is_some() || q.verdict.needs_review());
    let audio = super::companion::original_audio(library_path, companion_cache_dir, &track)?
        .unwrap_or_else(|| PathBuf::from(&track.path));
    Ok(audit::track_forensics(&audio, include_model)?)
}

#[tauri::command]
pub async fn track_forensics(
    state: State<'_, AppState>,
    track_id: TrackId,
) -> Result<TrackForensics, CommandError> {
    let library_path = state.library_path().to_path_buf();
    let companion_cache_dir = state.companion_cache_dir().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        forensics_for_track(&library_path, &companion_cache_dir, track_id)
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;

    use tempfile::TempDir;

    use super::*;
    use crate::commands::library::{tests::scanned_state, tracks};

    #[test]
    fn cache_names_carry_the_analyzer_and_image_versions() {
        let name = cache_name(TrackId(7), true, 1234, 3);
        assert_eq!(name, format!("7-log-1234-3-s{SPECTROGRAM_VERSION}.png"));
        // Images from before the image version existed never match.
        assert_ne!(name, "7-log-1234-3.png");
    }

    #[test]
    fn stale_images_are_removed_and_current_ones_kept() {
        let dir = TempDir::new().expect("tempdir");
        let current = cache_name(TrackId(7), false, 99, ANALYZER_VERSION);
        let in_flight = format!(
            "{}.partial.png",
            cache_name(TrackId(7), true, 99, ANALYZER_VERSION).trim_end_matches(".png")
        );
        let old_style = format!("7-lin-99-{ANALYZER_VERSION}.png");
        let other_track = cache_name(TrackId(8), false, 99, ANALYZER_VERSION);
        for name in [&current, &in_flight, &old_style, &other_track] {
            std::fs::write(dir.path().join(name), b"png").expect("write");
        }
        remove_stale_images(dir.path(), TrackId(7), 99);
        assert!(dir.path().join(&current).exists());
        assert!(dir.path().join(&in_flight).exists());
        assert!(!dir.path().join(&old_style).exists());
        assert!(dir.path().join(&other_track).exists());
    }

    #[test]
    fn set_review_returns_the_updated_track() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = tracks(&state).expect("tracks")[0].id;
        run_audit(state.library_path(), None, Arc::default(), &|_| {}).expect("audit");
        let track = mark_review(&state, id, ReviewStatus::VerifiedOk).expect("review");
        assert_eq!(
            track.quality.expect("report").review,
            ReviewStatus::VerifiedOk
        );
        let err = mark_review(&state, TrackId(999), ReviewStatus::VerifiedOk).expect_err("unknown");
        assert_eq!(err.code, "not_found");
    }

    #[test]
    fn audit_saves_waveforms_and_reports_progress() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 2);
        let seen = Mutex::new(0_u32);
        let report = run_audit(state.library_path(), None, Arc::default(), &|p| {
            *seen.lock().expect("lock") = p.done;
        })
        .expect("audit");
        assert_eq!(report.analyzed, 2);
        assert_eq!(*seen.lock().expect("lock"), 2);
        let id = tracks(&state).expect("tracks")[0].id;
        let peaks = waveform_peaks(&state, id).expect("peaks").expect("some");
        assert!(!peaks.buckets.is_empty());
        assert!(
            peaks
                .buckets
                .iter()
                .flatten()
                .all(|v| (-1.0..=1.0).contains(v))
        );
        // Nothing is pending afterwards.
        let again = run_audit(state.library_path(), None, Arc::default(), &|_| {}).expect("again");
        assert_eq!(again.analyzed, 0);
    }

    #[test]
    fn waveform_is_none_before_analysis() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = tracks(&state).expect("tracks")[0].id;
        assert!(waveform_peaks(&state, id).expect("peaks").is_none());
    }

    #[test]
    fn cancelled_audit_reports_skipped_tracks() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 3);
        let slot = state.start_job("an audit").expect("slot");
        state.cancel_audit();
        let report =
            run_audit(state.library_path(), None, slot.cancel_flag(), &|_| {}).expect("audit");
        assert!(report.cancelled);
        assert_eq!((report.analyzed, report.skipped), (0, 3));
        assert!(slot.cancel_flag().load(Ordering::Acquire));
        assert!(tracks(&state).expect("tracks")[0].quality.is_none());
    }

    #[test]
    fn spectrogram_is_cached_and_stale_images_are_removed() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = tracks(&state).expect("tracks")[0].id;
        let (lib, cache) = (state.library_path(), state.spectrogram_dir());

        let first = spectrogram(lib, cache, cache, id, false).expect("render");
        assert!(Path::new(&first.path).exists());
        let name = Path::new(&first.path).file_name().expect("file name");
        assert!(
            name.to_string_lossy()
                .starts_with(&format!("{}-lin-", id.0)),
            "named after the track and axis: {}",
            first.path
        );
        assert!(!first.log_frequency);
        assert_eq!(first.report.verdict, QualityVerdict::Pass);
        // The render also stored the report and waveform.
        assert!(waveform_peaks(&state, id).expect("peaks").is_some());

        // A second call reuses the file: its modification time is unchanged.
        let before = std::fs::metadata(&first.path)
            .and_then(|m| m.modified())
            .expect("mtime");
        std::thread::sleep(std::time::Duration::from_millis(20));
        let again = spectrogram(lib, cache, cache, id, false).expect("cached");
        assert_eq!(again.path, first.path);
        let after = std::fs::metadata(&again.path)
            .and_then(|m| m.modified())
            .expect("mtime");
        assert_eq!(before, after);
        assert_eq!(again.report, first.report);

        // The other axis is a separate image, uses the fast path without
        // re-analyzing the track, and keeps both cached files.
        let log = spectrogram(lib, cache, cache, id, true).expect("log");
        assert_ne!(log.path, first.path);
        assert_eq!(log.report.analyzed_at, first.report.analyzed_at);
        assert!(Path::new(&first.path).exists() && Path::new(&log.path).exists());

        // A leftover from an older version of the file is deleted; another
        // track's image is not.
        let stale = cache.join(format!("{}-lin-1-1.png", id.0));
        let other = cache.join(format!("{}-lin-1-1.png", id.0 + 100));
        std::fs::write(&stale, b"old").expect("stale");
        std::fs::write(&other, b"other").expect("other");
        spectrogram(lib, cache, cache, id, false).expect("cached");
        assert!(!stale.exists());
        assert!(other.exists());
    }

    #[test]
    fn stale_analyzer_version_reanalyzes_instead_of_fast_path() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = tracks(&state).expect("tracks")[0].id;
        let (lib, cache) = (state.library_path(), state.spectrogram_dir());

        // First render creates a current quality report; overwrite it with a stale version
        // and remove the cached PNG so the next call misses the cache.
        let first = spectrogram(lib, cache, cache, id, false).expect("render");
        std::fs::remove_file(&first.path).expect("remove png");
        let mut stale_report = first.report;
        stale_report.analyzer_version = ANALYZER_VERSION.saturating_sub(1);
        let library = Library::open(lib).expect("open");
        library
            .save_quality_report(id, &stale_report)
            .expect("save stale report");
        drop(library);

        let refreshed = spectrogram(lib, cache, cache, id, false).expect("refresh");
        assert_eq!(refreshed.report.analyzer_version, ANALYZER_VERSION);
        let stored = tracks(&state).expect("tracks")[0]
            .quality
            .clone()
            .expect("stored");
        assert_eq!(stored.analyzer_version, ANALYZER_VERSION);
    }

    #[test]
    fn spectrogram_of_a_missing_file_is_an_io_error() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let track = tracks(&state).expect("tracks").remove(0);
        std::fs::remove_file(&track.path).expect("remove");
        let err = spectrogram(
            state.library_path(),
            state.spectrogram_dir(),
            state.companion_cache_dir(),
            track.id,
            false,
        )
        .expect_err("missing");
        assert_eq!(err.code, "io");
    }

    #[test]
    fn track_forensics_returns_calibrated_profiles_and_expected_ceiling() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = tracks(&state).expect("tracks")[0].id;
        let forensics = forensics_for_track(state.library_path(), state.companion_cache_dir(), id)
            .expect("forensics");
        assert_eq!(forensics.mean_db.len(), 256);
        assert_eq!(forensics.hold_db.len(), 256);
        assert!(forensics.nyquist_hz > 0.0);
        assert!(forensics.expected_cutoff_hz.is_some());
    }
}
