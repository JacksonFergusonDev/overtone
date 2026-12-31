//! Library-wide spectral quality audit.
//!
//! Tracks are analyzed in parallel on a bounded rayon pool, read-only.
//! Results flow back to the calling thread, which owns the library
//! connection, and are saved in batched transactions. A file that can't be
//! decoded (or crashes the decoder) is recorded as Unchecked with the
//! reason, and the batch carries on.
//!
//! The same pass estimates each track's musical key ([`key`]) and stores it
//! as Overtone's own analysis, apart from the tags and DJ apps' values.
//!
//! [`key`]: overtone_audio::analysis::key

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

pub use overtone_audio::analysis::ANALYZER_VERSION;
use overtone_audio::analysis::key::{KEY_ALGORITHM, KEY_ALGORITHM_VERSION};
use overtone_audio::analysis::{
    AnalysisOptions, SpectrogramOptions, analyze, inspect_forensics,
    render_spectrogram as render_png, second_opinion, unchecked_report,
};
use overtone_library::{AnalysisRecord, Analyzed, Analyzer, Library};
use overtone_model::{
    ModelOpinion, MusicalKey, QualityReport, QualityVerdict, Track, TrackForensics, TrackId,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;

/// Worker threads for an audit. Four matches the M3's performance cores and
/// measured as the best sustained throughput on a fanless MacBook Air; see
/// "Measurements" in `engineering/decisions/audio-quality-analysis.md`.
pub const DEFAULT_AUDIT_THREADS: usize = 4;
/// Results saved per transaction.
const SAVE_BATCH: usize = 32;

/// Tuning for [`audit_tracks_with`].
#[derive(Debug, Clone)]
pub struct AuditOptions {
    pub threads: usize,
    /// Set to `true` to stop the audit. Tracks already being analyzed
    /// finish and are saved; the rest are skipped.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Save nothing about a file that can't be opened and count it as skipped,
    /// so a later audit tries again. Off by default: it is saved as Unchecked,
    /// with the reason, and stays so until someone audits it again.
    pub skip_unreadable: bool,
}

impl Default for AuditOptions {
    fn default() -> Self {
        Self {
            threads: DEFAULT_AUDIT_THREADS,
            cancel: None,
            skip_unreadable: false,
        }
    }
}

/// Progress after each analyzed track.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct AuditProgress {
    pub done: u32,
    pub total: u32,
    pub track_id: TrackId,
    pub verdict: QualityVerdict,
}

/// Counts of verdicts from one audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct VerdictCounts {
    pub pass: u32,
    pub warning: u32,
    pub suspect: u32,
    pub inconclusive: u32,
    /// Files that couldn't be analyzed.
    pub unchecked: u32,
}

impl VerdictCounts {
    pub(crate) fn add(&mut self, verdict: QualityVerdict) {
        let slot = match verdict {
            QualityVerdict::Pass => &mut self.pass,
            QualityVerdict::Warning => &mut self.warning,
            QualityVerdict::Suspect => &mut self.suspect,
            QualityVerdict::Inconclusive => &mut self.inconclusive,
            QualityVerdict::Unchecked => &mut self.unchecked,
        };
        *slot += 1;
    }
}

/// Summary of a finished audit.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct AuditReport {
    pub analyzed: u32,
    /// Tracks left unanalyzed because the audit was cancelled.
    pub skipped: u32,
    /// Whether the audit was stopped before it finished.
    pub cancelled: bool,
    pub verdicts: VerdictCounts,
    /// Tracks now flagged Warning or Suspect, in the order they finished.
    pub flagged: Vec<TrackId>,
    pub analyzer_version: u32,
    pub elapsed_ms: u64,
    /// Tracks Symphonia couldn't decode that ffmpeg analyzed instead.
    pub decoded_with_ffmpeg: u32,
    /// Whether ffmpeg was available as a fallback decoder.
    pub ffmpeg_available: bool,
}

/// Analyzes `ids` with the default thread count. See [`audit_tracks_with`].
pub fn audit_tracks(
    library: &mut Library,
    ids: &[TrackId],
    on_progress: &(dyn Fn(AuditProgress) + Sync),
) -> Result<AuditReport, CoreError> {
    audit_tracks_with(library, ids, AuditOptions::default(), on_progress)
}

/// The key analyzer whose results the audit stores.
pub const KEY_ANALYZER: Analyzer<'static> = Analyzer {
    algorithm: KEY_ALGORITHM,
    version: KEY_ALGORITHM_VERSION,
};

/// Analyzes every track with no report, or a report from an older analyzer,
/// or no current key analysis.
pub fn audit_pending(
    library: &mut Library,
    on_progress: &(dyn Fn(AuditProgress) + Sync),
) -> Result<AuditReport, CoreError> {
    let ids = pending_ids(library)?;
    audit_tracks(library, &ids, on_progress)
}

/// Tracks an audit should analyze: those with no quality report or one
/// from an older analyzer, then those whose key analysis is missing or
/// stale (analyzed before key analysis existed, or since re-encoded).
pub fn pending_ids(library: &Library) -> Result<Vec<TrackId>, CoreError> {
    let mut ids = library.tracks_needing_analysis(ANALYZER_VERSION)?;
    let seen: std::collections::HashSet<TrackId> = ids.iter().copied().collect();
    ids.extend(
        library
            .tracks_needing_key_analysis(KEY_ANALYZER)?
            .into_iter()
            .filter(|id| !seen.contains(id)),
    );
    Ok(ids)
}

/// One analyzed track on its way to the saving thread.
struct Finished {
    record: AnalysisRecord,
    by_ffmpeg: bool,
    /// The analyzed key, or `None` for silence or a file that couldn't be
    /// decoded. Both are stored, so neither is retried until the analyzer
    /// or the audio changes.
    key: Option<MusicalKey>,
    /// The track's audio hash when the audit started. If a scan replaces it
    /// before the result is saved, the track is due for another audit.
    audio_hash: Option<String>,
}

/// Analyzes `ids` in parallel and saves each report, waveform, and analyzed
/// key. Audio files are only read, and the key never goes into tags. Unknown track ids are an error before any work
/// starts; per-file failures are recorded as Unchecked.
pub fn audit_tracks_with(
    library: &mut Library,
    ids: &[TrackId],
    options: AuditOptions,
    on_progress: &(dyn Fn(AuditProgress) + Sync),
) -> Result<AuditReport, CoreError> {
    let started = Instant::now();
    let jobs: Vec<(TrackId, PathBuf, Option<String>)> = ids
        .iter()
        .map(|&id| {
            let track = library.track(id)?;
            Ok((id, PathBuf::from(track.path), track.audio_hash))
        })
        .collect::<Result<_, CoreError>>()?;
    let total = u32::try_from(jobs.len()).unwrap_or(u32::MAX);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(options.threads.max(1))
        .thread_name(|i| format!("overtone-audit-{i}"))
        .build()
        .map_err(|err| CoreError::Worker(err.to_string()))?;

    let mut report = AuditReport {
        analyzed: 0,
        skipped: 0,
        cancelled: false,
        verdicts: VerdictCounts::default(),
        flagged: Vec::new(),
        analyzer_version: ANALYZER_VERSION,
        elapsed_ms: 0,
        decoded_with_ffmpeg: 0,
        ffmpeg_available: false,
    };
    let analysis_options = AnalysisOptions {
        fallback: overtone_ffmpeg::Ffmpeg::locate().ok(),
        key: true,
        model: true,
        ..AnalysisOptions::default()
    };
    report.ffmpeg_available = analysis_options.fallback.is_some();
    let skip_unreadable = options.skip_unreadable;
    let unreadable = AtomicU32::new(0);
    let unreadable_ref = &unreadable;
    let cancel = options.cancel;
    let is_cancelled = move || {
        cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    let (sender, receiver) = mpsc::channel::<Finished>();
    let analysis_options = &analysis_options;
    std::thread::scope(|scope| -> Result<(), CoreError> {
        scope.spawn(move || {
            pool.install(|| {
                jobs.par_iter()
                    .for_each_with(sender, |sender, (id, path, audio_hash)| {
                        if is_cancelled() {
                            return;
                        }
                        let finished = match analyze(path, analysis_options) {
                            Ok(analysis) => Finished {
                                record: AnalysisRecord {
                                    track: *id,
                                    report: analysis.report,
                                    waveform: Some(analysis.waveform.encode()),
                                    loudness: Some(analysis.loudness),
                                },
                                by_ffmpeg: analysis.decoded_by_ffmpeg,
                                key: analysis.key.flatten(),
                                audio_hash: audio_hash.clone(),
                            },
                            Err(_) if skip_unreadable && !crate::scan::is_readable(path) => {
                                unreadable_ref.fetch_add(1, Ordering::Relaxed);
                                return;
                            }
                            Err(err) => Finished {
                                record: AnalysisRecord {
                                    track: *id,
                                    report: unchecked_report(err.to_string()),
                                    waveform: None,
                                    loudness: None,
                                },
                                by_ffmpeg: false,
                                key: None,
                                audio_hash: audio_hash.clone(),
                            },
                        };
                        // The receiver only hangs up after a save error.
                        let _ = sender.send(finished);
                    });
            });
        });

        let mut batch = Vec::with_capacity(SAVE_BATCH);
        let mut keys = Vec::with_capacity(SAVE_BATCH);
        for Finished {
            record,
            by_ffmpeg,
            key,
            audio_hash,
        } in receiver
        {
            report.decoded_with_ffmpeg += u32::from(by_ffmpeg);
            keys.push(Analyzed {
                track_id: record.track,
                value: key.map(|k| k.name().to_string()),
                audio_hash,
            });
            let verdict = record.report.verdict;
            report.analyzed += 1;
            report.verdicts.add(verdict);
            if verdict.needs_review() {
                report.flagged.push(record.track);
            }
            on_progress(AuditProgress {
                done: report.analyzed,
                total,
                track_id: record.track,
                verdict,
            });
            batch.push(record);
            if batch.len() >= SAVE_BATCH {
                library.save_analysis_batch(&batch)?;
                library.save_analyzed_keys(KEY_ANALYZER, &keys)?;
                batch.clear();
                keys.clear();
            }
        }
        library.save_analysis_batch(&batch)?;
        library.save_analyzed_keys(KEY_ANALYZER, &keys)?;
        Ok(())
    })?;
    report.skipped = total.saturating_sub(report.analyzed);
    report.cancelled = report.skipped > unreadable.into_inner();
    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

/// Whether `report` came from this analyzer and the file at `path` hasn't
/// changed since.
fn stored_report_is_current(report: Option<&QualityReport>, path: &Path) -> bool {
    report.is_some_and(|report| {
        report.analyzer_version == ANALYZER_VERSION
            && std::fs::metadata(path)
                .is_ok_and(|m| crate::modified_millis(&m) <= report.analyzed_at)
    })
}

/// The model opinion stored in `report`, when it can stand in for running
/// the model again on the file at `path`: the report came from this
/// analyzer and the file hasn't changed since.
pub fn reusable_opinion(report: Option<&QualityReport>, path: &Path) -> Option<ModelOpinion> {
    if !stored_report_is_current(report, path) {
        return None;
    }
    report.and_then(|report| report.model.clone())
}

/// Computes on-demand forensic evidence for spectrogram overlays and the
/// aligned Mean + Peak-Hold spectrum profile.
pub fn track_forensics(path: &Path, include_model: bool) -> Result<TrackForensics, CoreError> {
    let fallback = overtone_ffmpeg::Ffmpeg::locate().ok();
    Ok(inspect_forensics(path, include_model, fallback.as_ref())?)
}

/// Whether `report` is a completed quality verdict produced by the current
/// analyzer version (so rendering a spectrogram does not need to re-run
/// forensics, loudness, or ML scoring).
#[must_use]
pub fn report_is_current_verdict(report: Option<&QualityReport>) -> bool {
    report.is_some_and(|report| {
        report.verdict != QualityVerdict::Unchecked && report.analyzer_version == ANALYZER_VERSION
    })
}

/// Renders a spectrogram PNG directly in parallel without running forensics,
/// loudness, or model scoring. Use when a track already has a stored quality
/// report.
pub fn render_spectrogram(path: &Path, options: &SpectrogramOptions) -> Result<(), CoreError> {
    let fallback = overtone_ffmpeg::Ffmpeg::locate().ok();
    render_png(path, options, fallback.as_ref())?;
    Ok(())
}

/// Renders a spectrogram PNG for `track` at `output` and returns its quality
/// report. Uses the fast spectrogram-only renderer when `track` already has a
/// current non-unchecked verdict; otherwise runs a single-track analysis
/// (without writing back to the library) to produce both the PNG and verdict.
pub fn render_track_spectrogram(
    track: &Track,
    output: PathBuf,
    log_frequency: bool,
) -> Result<QualityReport, CoreError> {
    let mut options = SpectrogramOptions::new(output);
    options.log_frequency = log_frequency;
    let path = Path::new(&track.path);
    if report_is_current_verdict(track.quality.as_ref())
        && let Some(report) = track.quality.clone()
    {
        render_spectrogram(path, &options)?;
        return Ok(report);
    }
    let analysis = analyze(
        path,
        &AnalysisOptions {
            spectrogram: Some(options),
            fallback: overtone_ffmpeg::Ffmpeg::locate().ok(),
            // Only the image and verdict are shown.
            skip_loudness: true,
            key: false,
            model: true,
        },
    )?;
    Ok(analysis.report)
}

/// Analyzes one track, optionally writing a spectrogram PNG, and saves its
/// report and waveform like an audit does. Returns the stored report, which
/// keeps any review the DJ already made. Unlike an audit, a file that can't
/// be decoded is an error, since the caller asked for this track.
pub fn analyze_one(
    library: &mut Library,
    id: TrackId,
    spectrogram: Option<SpectrogramOptions>,
) -> Result<QualityReport, CoreError> {
    let track = library.track(id)?;
    let path = Path::new(&track.path);
    // Rendering a spectrogram doesn't need loudness again when the stored
    // one came from this analyzer and the file hasn't changed since.
    let skip_loudness = spectrogram.is_some()
        && stored_report_is_current(track.quality.as_ref(), path)
        && library.loudness(id)?.is_some();
    // Likewise the model's opinion, which costs about 2 s per track.
    let stored_opinion = skip_loudness
        .then(|| reusable_opinion(track.quality.as_ref(), path))
        .flatten();
    let mut analysis = analyze(
        path,
        &AnalysisOptions {
            spectrogram,
            fallback: overtone_ffmpeg::Ffmpeg::locate().ok(),
            skip_loudness,
            key: false,
            model: stored_opinion.is_none(),
        },
    )?;
    if let Some(opinion) = stored_opinion {
        let sample_rate_hz = analysis.sample_rate_hz;
        second_opinion::combine(&mut analysis.report, opinion, sample_rate_hz);
    }
    library.save_analysis_batch(&[AnalysisRecord {
        track: id,
        report: analysis.report.clone(),
        waveform: Some(analysis.waveform.encode()),
        loudness: (!skip_loudness).then_some(analysis.loudness),
    }])?;
    Ok(library.track(id)?.quality.unwrap_or(analysis.report))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use overtone_audio::analysis::Waveform;
    use overtone_library::ScannedTrack;
    use overtone_testkit::{Fixture, Signal, TempLibrary};

    use super::*;

    fn add(temp: &mut TempLibrary, name: &str, signal: &Signal) -> TrackId {
        let path = temp.add_fixture(name, signal, Fixture::Flac { bits: 16 });
        let size = std::fs::metadata(&path).expect("stat").len();
        temp.library
            .upsert_scanned(&ScannedTrack {
                path: path.display().to_string(),
                file_size: size,
                ..ScannedTrack::default()
            })
            .expect("insert")
            .0
    }

    #[test]
    fn audits_pending_tracks_and_records_failures() {
        let mut temp = TempLibrary::new();
        let good = add(&mut temp, "full", &Signal::noise(22_050.0));
        let fake = add(&mut temp, "fake", &Signal::noise(16_000.0));
        let broken_path = temp.music_dir().join("broken.flac");
        std::fs::write(&broken_path, b"fLaC not really").expect("write broken");
        let broken = temp
            .library
            .upsert_scanned(&ScannedTrack {
                path: broken_path.display().to_string(),
                file_size: 15,
                ..ScannedTrack::default()
            })
            .expect("insert")
            .0;
        let before = std::fs::read(&broken_path).expect("read");

        let seen = Mutex::new(Vec::new());
        let report = audit_pending(&mut temp.library, &|p| {
            seen.lock().expect("lock").push(p.done);
        })
        .expect("audit");

        assert_eq!(report.analyzed, 3);
        assert_eq!(report.verdicts.pass, 1);
        assert_eq!(report.verdicts.suspect, 1);
        assert_eq!(report.verdicts.unchecked, 1);
        assert_eq!(report.flagged, vec![fake]);
        let mut done = seen.into_inner().expect("lock");
        done.sort_unstable();
        assert_eq!(done, vec![1, 2, 3]);

        let stored = temp
            .library
            .track(broken)
            .expect("broken")
            .quality
            .expect("report");
        assert_eq!(stored.verdict, QualityVerdict::Unchecked);
        assert!(stored.reason.is_some());
        assert_eq!(std::fs::read(&broken_path).expect("read"), before);

        let peaks = temp.library.waveform(good).expect("query").expect("peaks");
        let waveform = Waveform::decode(&peaks.data).expect("decode");
        assert!(!waveform.buckets.is_empty());
        assert!(temp.library.waveform(broken).expect("query").is_none());

        // Nothing is pending once every track has a current report.
        let again = audit_pending(&mut temp.library, &|_| {}).expect("re-audit");
        assert_eq!(again.analyzed, 0);
    }

    #[test]
    fn audit_stores_the_key_as_analysis_and_leaves_the_file_alone() {
        let mut temp = TempLibrary::new();
        // Six seconds of an A minor triad, in stereo.
        let signal = Signal {
            seconds: 6.0,
            ..Signal::cd(20_000.0)
        };
        let rate = f64::from(signal.sample_rate);
        let samples: Vec<f32> = (0..signal.frames())
            .flat_map(|i| {
                let t = i as f64 / rate;
                let s: f64 = [220.0, 261.63, 329.63]
                    .iter()
                    .map(|hz| 0.2 * (2.0 * std::f64::consts::PI * hz * t).sin())
                    .sum();
                #[allow(clippy::cast_possible_truncation, reason = "a test signal")]
                let s = s as f32;
                [s, s]
            })
            .collect();
        let path = temp.music_dir().join("triad.wav");
        std::fs::create_dir_all(temp.music_dir()).expect("music dir");
        overtone_testkit::write_samples(&path, &samples, &signal, Fixture::Wav { bits: 16 })
            .expect("write");
        let before = std::fs::read(&path).expect("read");
        let id = temp
            .library
            .upsert_scanned(&ScannedTrack {
                path: path.display().to_string(),
                file_size: before.len() as u64,
                ..ScannedTrack::default()
            })
            .expect("insert")
            .0;

        audit_pending(&mut temp.library, &|_| {}).expect("audit");
        let track = temp.library.track(id).expect("track");
        assert_eq!(
            track.key_bpm.key_source,
            Some(overtone_model::KeyBpmSource::Analysis)
        );
        assert_eq!(
            track.key_bpm.key.and_then(|k| k.camelot).as_deref(),
            Some("8A")
        );
        assert_eq!(track.tags.key, None, "nothing is written to the tags");
        assert_eq!(std::fs::read(&path).expect("read"), before);
        assert!(pending_ids(&temp.library).expect("pending").is_empty());
    }

    #[test]
    fn cancelled_audit_skips_remaining_tracks() {
        let mut temp = TempLibrary::new();
        let ids: Vec<TrackId> = (0..3)
            .map(|i| add(&mut temp, &format!("t{i}"), &Signal::noise(22_050.0)))
            .collect();
        let cancel = Arc::new(AtomicBool::new(true));
        let options = AuditOptions {
            threads: 2,
            cancel: Some(Arc::clone(&cancel)),
            ..AuditOptions::default()
        };
        let report = audit_tracks_with(&mut temp.library, &ids, options, &|_| {}).expect("audit");
        assert!(report.cancelled);
        assert_eq!(report.analyzed, 0);
        assert_eq!(report.skipped, 3);
        assert!(temp.library.track(ids[0]).expect("track").quality.is_none());

        cancel.store(false, Ordering::Relaxed);
        let options = AuditOptions {
            threads: 2,
            cancel: Some(cancel),
            ..AuditOptions::default()
        };
        let report = audit_tracks_with(&mut temp.library, &ids, options, &|_| {}).expect("audit");
        assert!(!report.cancelled);
        assert_eq!((report.analyzed, report.skipped), (3, 0));
    }

    #[test]
    fn analyze_one_saves_report_and_waveform_and_writes_the_png() {
        let mut temp = TempLibrary::new();
        let id = add(&mut temp, "one", &Signal::noise(16_000.0));
        let png = temp.dir.path().join("one.png");
        let report = analyze_one(
            &mut temp.library,
            id,
            Some(SpectrogramOptions::new(png.clone())),
        )
        .expect("analyze");
        assert_eq!(report.verdict, QualityVerdict::Suspect);
        assert!(png.exists());
        assert!(temp.library.waveform(id).expect("query").is_some());
        assert_eq!(temp.library.track(id).expect("track").quality, Some(report));
    }

    #[test]
    fn rendering_again_keeps_the_stored_loudness() {
        let mut temp = TempLibrary::new();
        let id = add(&mut temp, "loud", &Signal::noise(16_000.0));
        analyze_one(&mut temp.library, id, None).expect("analyze");
        let measured = temp.library.loudness(id).expect("query").expect("loudness");
        assert!(measured.true_peak_dbtp.is_some());

        let png = temp.dir.path().join("loud.png");
        analyze_one(
            &mut temp.library,
            id,
            Some(SpectrogramOptions::new(png.clone())),
        )
        .expect("render");
        assert!(png.exists());
        assert_eq!(temp.library.loudness(id).expect("query"), Some(measured));
    }

    #[test]
    fn a_spectrogram_that_cant_be_saved_is_an_io_error() {
        let mut temp = TempLibrary::new();
        let id = add(&mut temp, "spec", &Signal::noise(16_000.0));
        let track = temp.library.track(id).expect("track");
        // A file where the folder should be.
        let blocked = temp.dir.path().join("file");
        std::fs::write(&blocked, b"").expect("write");
        let err = render_track_spectrogram(&track, blocked.join("spec.png"), false)
            .expect_err("can't be saved");
        assert_eq!(err.code(), overtone_model::ErrorCode::Io, "{err:?}");
    }

    #[test]
    fn render_track_spectrogram_reuses_current_verdict_and_reanalyzes_stale_ones() {
        let mut temp = TempLibrary::new();
        let id = add(&mut temp, "spec", &Signal::noise(16_000.0));
        let track = temp.library.track(id).expect("track");
        let first_png = temp.dir.path().join("first.png");
        let report = render_track_spectrogram(&track, first_png.clone(), false).expect("render");
        assert!(first_png.exists());
        assert_eq!(report.verdict, QualityVerdict::Suspect);
        assert_eq!(report.analyzer_version, ANALYZER_VERSION);
        assert!(report_is_current_verdict(Some(&report)));

        // Re-rendering with a current report reuses it verbatim.
        let mut with_current = track.clone();
        with_current.quality = Some(report.clone());
        let second_png = temp.dir.path().join("second.png");
        let reused =
            render_track_spectrogram(&with_current, second_png.clone(), true).expect("reuse");
        assert!(second_png.exists());
        assert_eq!(reused, report);

        // Stale analyzer version or Unchecked verdict triggers fresh analysis.
        let mut stale = report;
        stale.analyzer_version = ANALYZER_VERSION.saturating_sub(1);
        assert!(!report_is_current_verdict(Some(&stale)));
        let mut unchecked = stale.clone();
        unchecked.analyzer_version = ANALYZER_VERSION;
        unchecked.verdict = QualityVerdict::Unchecked;
        assert!(!report_is_current_verdict(Some(&unchecked)));
    }
}
