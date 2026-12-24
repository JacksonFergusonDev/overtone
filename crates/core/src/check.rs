//! Standalone spectral quality check for files, folders, and archives
//! (`.zip`, `.7z`) without importing into Overtone's library.
//!
//! Runs the same spectral + trained transcode model (`lossprint`) + `ffmpeg`
//! fallback analysis as library audits, read-only and in parallel on a bounded
//! `rayon` pool. Never opens or modifies the library database.

mod archive;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use overtone_audio::analysis::{
    ANALYZER_VERSION, AnalysisOptions, Waveform, analyze, unchecked_report,
};
use overtone_model::{AudioFormat, QualityReport, is_audio_extension};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use walkdir::{DirEntry, WalkDir};

use crate::CoreError;
use crate::audit::{DEFAULT_AUDIT_THREADS, VerdictCounts};

pub use archive::{ArchiveFormat, is_archive_path, is_rar_path};

/// Folder and file names skipped during recursive folder walks, beyond
/// dot-prefixed hidden entries.
const SKIPPED_NAMES: &[&str] = &["$RECYCLE.BIN", "System Volume Information"];

/// Tuning for [`check_paths_with`].
#[derive(Debug, Clone)]
pub struct CheckOptions {
    pub threads: usize,
    /// Set to `true` to stop discovery, extraction, or analysis early.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Directory where archive audio entries are extracted. When `Some`, the
    /// extracted files remain on disk after [`check_paths_with`] returns so
    /// the caller (e.g. the desktop app) can inspect spectrograms, forensics,
    /// and playback for the session. When `None`, a temporary directory is
    /// created and cleaned up before returning.
    pub extract_dir: Option<PathBuf>,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self {
            threads: DEFAULT_AUDIT_THREADS,
            cancel: None,
            extract_dir: None,
        }
    }
}

/// Phase reported in [`CheckProgress`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CheckPhase {
    Discovering,
    Extracting,
    Analyzing,
}

/// One analyzed file in a standalone check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CheckedFile {
    /// Stable 1-based identifier within this check session.
    pub id: u32,
    /// Human-friendly display path (filename, folder-relative path, or
    /// `archive.zip › inner/path.flac`).
    pub display_path: String,
    /// Original path on disk (either the audio file or the archive file).
    pub source_path: String,
    /// Entry path inside the archive when this file came from an archive.
    pub archive_entry: Option<String>,
    pub format: Option<AudioFormat>,
    pub duration_ms: Option<u64>,
    pub sample_rate_hz: Option<u32>,
    pub channels: Option<u16>,
    pub bits_per_sample: Option<u16>,
    pub bitrate_kbps: Option<u32>,
    pub file_size: u64,
    pub report: QualityReport,
    pub decoded_with_ffmpeg: bool,
}

/// An input path or archive that couldn't be read or extracted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CheckFailure {
    pub path: String,
    pub reason: String,
}

/// Progress update emitted during [`check_paths_with`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CheckProgress {
    pub phase: CheckPhase,
    pub done: u32,
    pub total: u32,
    /// Current file or archive being discovered/extracted/analyzed.
    pub current: Option<String>,
    /// Set when a file finishes analysis so callers can stream results live.
    pub item: Option<CheckedFile>,
}

/// Summary and results of a standalone check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CheckReport {
    pub items: Vec<CheckedFile>,
    pub failures: Vec<CheckFailure>,
    pub verdicts: VerdictCounts,
    pub analyzed: u32,
    /// Discovered files left unanalyzed because the check was cancelled.
    pub skipped: u32,
    pub cancelled: bool,
    pub analyzer_version: u32,
    pub elapsed_ms: u64,
    pub decoded_with_ffmpeg: u32,
    pub ffmpeg_available: bool,
}

/// Session-local metadata kept by the desktop app to support spectrogram,
/// forensics, and playback on checked files without importing them.
#[derive(Debug, Clone)]
pub struct CheckedSessionItem {
    pub id: u32,
    pub display_path: String,
    pub source_path: String,
    pub archive_entry: Option<String>,
    /// Actual file on disk to decode/inspect/play (loose file or extracted
    /// temp file inside `extract_dir`).
    pub readable_path: PathBuf,
    pub duration_ms: Option<u64>,
    pub report: QualityReport,
    pub waveform: Option<Waveform>,
}

/// Full return value of [`check_paths_with`].
#[derive(Debug)]
pub struct CheckOutcome {
    pub report: CheckReport,
    pub session_items: Vec<CheckedSessionItem>,
}

struct Target {
    id: u32,
    display_path: String,
    source_path: String,
    archive_entry: Option<String>,
    readable_path: PathBuf,
    file_size: u64,
}

/// Checks audio quality of any mix of files, folders, and archives (`.zip`,
/// `.7z`, `.rar`) without opening or modifying Overtone's library.
pub fn check_paths_with(
    paths: &[PathBuf],
    options: &CheckOptions,
    on_progress: &(dyn Fn(CheckProgress) + Sync),
) -> Result<CheckOutcome, CoreError> {
    let started = Instant::now();
    let cancel = options.cancel.as_deref();
    let ffmpeg = overtone_ffmpeg::Ffmpeg::locate().ok();
    let ffmpeg_available = ffmpeg.is_some();

    let owned_temp = if options.extract_dir.is_none() {
        Some(tempfile::tempdir().map_err(|err| {
            CoreError::Fs(overtone_fs::FsError::Io {
                path: std::env::temp_dir(),
                source: err,
            })
        })?)
    } else {
        None
    };
    let extract_root = options
        .extract_dir
        .as_deref()
        .or_else(|| owned_temp.as_ref().map(tempfile::TempDir::path))
        .expect("extract root exists");

    let mut targets = Vec::new();
    let mut failures = Vec::new();
    let mut archive_counter = 0_u32;

    for raw in paths {
        if is_cancelled(cancel) {
            break;
        }
        discover_input(
            raw,
            extract_root,
            &mut archive_counter,
            cancel,
            on_progress,
            &mut targets,
            &mut failures,
        );
    }

    let total = u32::try_from(targets.len()).unwrap_or(u32::MAX);
    if targets.is_empty() {
        return Ok(CheckOutcome {
            report: CheckReport {
                items: Vec::new(),
                failures,
                verdicts: VerdictCounts::default(),
                analyzed: 0,
                skipped: 0,
                cancelled: is_cancelled(cancel),
                analyzer_version: ANALYZER_VERSION,
                elapsed_ms: elapsed_ms(started),
                decoded_with_ffmpeg: 0,
                ffmpeg_available,
            },
            session_items: Vec::new(),
        });
    }

    on_progress(CheckProgress {
        phase: CheckPhase::Analyzing,
        done: 0,
        total,
        current: None,
        item: None,
    });

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(options.threads.max(1))
        .thread_name(|i| format!("overtone-check-{i}"))
        .build()
        .map_err(|err| CoreError::Worker(err.to_string()))?;

    let analysis_options = AnalysisOptions {
        spectrogram: None,
        fallback: ffmpeg,
        skip_loudness: true,
        key: false,
        model: true,
    };

    let (tx, rx) = mpsc::channel::<(CheckedFile, CheckedSessionItem)>();
    let mut items = Vec::with_capacity(targets.len());
    let mut session_items = Vec::with_capacity(targets.len());
    let mut verdicts = VerdictCounts::default();
    let mut decoded_with_ffmpeg = 0_u32;

    std::thread::scope(|scope| {
        let work = &targets;
        let opts = &analysis_options;
        scope.spawn(move || {
            pool.install(|| {
                work.par_iter().for_each_with(tx, |sender, target| {
                    if is_cancelled(cancel) {
                        return;
                    }
                    let outcome = analyze_target(target, opts);
                    let _ = sender.send(outcome);
                });
            });
        });

        for (idx, (checked, session)) in rx.into_iter().enumerate() {
            let done = u32::try_from(idx + 1).unwrap_or(u32::MAX);
            verdicts.add(checked.report.verdict);
            if checked.decoded_with_ffmpeg {
                decoded_with_ffmpeg += 1;
            }
            on_progress(CheckProgress {
                phase: CheckPhase::Analyzing,
                done,
                total,
                current: Some(checked.display_path.clone()),
                item: Some(checked.clone()),
            });
            items.push(checked);
            session_items.push(session);
        }
    });

    // Preserve discovery order for deterministic output and easy reading.
    items.sort_by_key(|item| item.id);
    session_items.sort_by_key(|item| item.id);

    let analyzed = u32::try_from(items.len()).unwrap_or(u32::MAX);
    let skipped = total.saturating_sub(analyzed);
    let cancelled = is_cancelled(cancel) && skipped > 0;

    Ok(CheckOutcome {
        report: CheckReport {
            items,
            failures,
            verdicts,
            analyzed,
            skipped,
            cancelled,
            analyzer_version: ANALYZER_VERSION,
            elapsed_ms: elapsed_ms(started),
            decoded_with_ffmpeg,
            ffmpeg_available,
        },
        session_items,
    })
}

fn discover_input(
    raw: &Path,
    extract_root: &Path,
    archive_counter: &mut u32,
    cancel: Option<&AtomicBool>,
    on_progress: &(dyn Fn(CheckProgress) + Sync),
    targets: &mut Vec<Target>,
    failures: &mut Vec<CheckFailure>,
) {
    let display_input = raw.to_string_lossy().into_owned();
    let metadata = match std::fs::metadata(raw) {
        Ok(meta) => meta,
        Err(err) => {
            failures.push(CheckFailure {
                path: display_input,
                reason: err.to_string(),
            });
            return;
        }
    };

    if metadata.is_dir() {
        on_progress(CheckProgress {
            phase: CheckPhase::Discovering,
            done: u32::try_from(targets.len()).unwrap_or(u32::MAX),
            total: 0,
            current: Some(display_input.clone()),
            item: None,
        });
        let root_name = raw
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned());
        let walker = WalkDir::new(raw)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| entry.depth() == 0 || !is_skipped(entry));
        for entry in walker {
            if is_cancelled(cancel) {
                break;
            }
            match entry {
                Ok(entry) => {
                    if !entry.file_type().is_file() || !has_audio_extension(entry.path()) {
                        continue;
                    }
                    let file_size = entry.metadata().map_or(0, |m| m.len());
                    let rel = entry
                        .path()
                        .strip_prefix(raw)
                        .unwrap_or_else(|_| entry.path())
                        .to_string_lossy()
                        .replace('\\', "/");
                    let display_path = if root_name.is_empty() {
                        rel
                    } else {
                        format!("{root_name}/{rel}")
                    };
                    let id = next_id(targets);
                    targets.push(Target {
                        id,
                        display_path,
                        source_path: entry.path().to_string_lossy().into_owned(),
                        archive_entry: None,
                        readable_path: entry.into_path(),
                        file_size,
                    });
                }
                Err(err) => {
                    let path = err
                        .path()
                        .map_or_else(|| raw.to_path_buf(), Path::to_path_buf);
                    failures.push(CheckFailure {
                        path: path.to_string_lossy().into_owned(),
                        reason: err.to_string(),
                    });
                }
            }
        }
        return;
    }

    if !metadata.is_file() {
        failures.push(CheckFailure {
            path: display_input,
            reason: "Not a regular file or folder.".into(),
        });
        return;
    }

    if is_rar_path(raw) {
        failures.push(CheckFailure {
            path: display_input,
            reason:
                "RAR archives aren't supported directly. Extract the archive first and check the folder."
                    .into(),
        });
        return;
    }

    if is_archive_path(raw) {
        let archive_name = raw.file_name().map_or_else(
            || display_input.clone(),
            |n| n.to_string_lossy().into_owned(),
        );
        *archive_counter += 1;
        let dest = extract_root.join(format!("archive-{:04}", *archive_counter));
        let mut extracted_count = 0_u32;
        on_progress(CheckProgress {
            phase: CheckPhase::Extracting,
            done: 0,
            total: 0,
            current: Some(archive_name.clone()),
            item: None,
        });
        match archive::extract_audio_entries(raw, &dest, cancel, &mut |entry_name| {
            extracted_count += 1;
            on_progress(CheckProgress {
                phase: CheckPhase::Extracting,
                done: extracted_count,
                total: 0,
                current: Some(format!("{archive_name} › {entry_name}")),
                item: None,
            });
        }) {
            Ok(archive::Extracted {
                entries,
                failures: unreadable,
            }) => {
                if entries.is_empty() && unreadable.is_empty() && !is_cancelled(cancel) {
                    failures.push(CheckFailure {
                        path: display_input,
                        reason: "Archive contains no supported audio files.".into(),
                    });
                } else {
                    for entry in entries {
                        let id = next_id(targets);
                        targets.push(Target {
                            id,
                            display_path: format!("{archive_name} › {}", entry.entry_name),
                            source_path: display_input.clone(),
                            archive_entry: Some(entry.entry_name),
                            readable_path: entry.path,
                            file_size: entry.file_size,
                        });
                    }
                    for (entry, reason) in unreadable {
                        failures.push(CheckFailure {
                            path: format!("{display_input} › {entry}"),
                            reason,
                        });
                    }
                }
            }
            Err(err) => {
                failures.push(CheckFailure {
                    path: display_input,
                    reason: err.to_string(),
                });
            }
        }
        return;
    }

    if has_audio_extension(raw) {
        let display_path = raw.file_name().map_or_else(
            || display_input.clone(),
            |n| n.to_string_lossy().into_owned(),
        );
        let id = next_id(targets);
        targets.push(Target {
            id,
            display_path,
            source_path: display_input,
            archive_entry: None,
            readable_path: raw.to_path_buf(),
            file_size: metadata.len(),
        });
    } else {
        failures.push(CheckFailure {
            path: display_input,
            reason: "Unsupported file format (expected an audio file or .zip/.7z archive).".into(),
        });
    }
}

fn analyze_target(target: &Target, options: &AnalysisOptions) -> (CheckedFile, CheckedSessionItem) {
    match analyze(&target.readable_path, options) {
        Ok(analysis) => {
            let bitrate_kbps = estimate_bitrate_kbps(target.file_size, analysis.duration_ms);
            let checked = CheckedFile {
                id: target.id,
                display_path: target.display_path.clone(),
                source_path: target.source_path.clone(),
                archive_entry: target.archive_entry.clone(),
                format: Some(analysis.stream.format),
                duration_ms: Some(analysis.duration_ms),
                sample_rate_hz: Some(analysis.sample_rate_hz),
                channels: Some(analysis.stream.channels),
                bits_per_sample: analysis
                    .stream
                    .bits_per_sample
                    .and_then(|b| u16::try_from(b).ok()),
                bitrate_kbps,
                file_size: target.file_size,
                report: analysis.report.clone(),
                decoded_with_ffmpeg: analysis.decoded_by_ffmpeg,
            };
            let session = CheckedSessionItem {
                id: target.id,
                display_path: target.display_path.clone(),
                source_path: target.source_path.clone(),
                archive_entry: target.archive_entry.clone(),
                readable_path: target.readable_path.clone(),
                duration_ms: Some(analysis.duration_ms),
                report: analysis.report,
                waveform: Some(analysis.waveform),
            };
            (checked, session)
        }
        Err(err) => {
            let report = unchecked_report(err.to_string());
            let checked = CheckedFile {
                id: target.id,
                display_path: target.display_path.clone(),
                source_path: target.source_path.clone(),
                archive_entry: target.archive_entry.clone(),
                format: target
                    .readable_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .and_then(AudioFormat::from_extension),
                duration_ms: None,
                sample_rate_hz: None,
                channels: None,
                bits_per_sample: None,
                bitrate_kbps: None,
                file_size: target.file_size,
                report: report.clone(),
                decoded_with_ffmpeg: false,
            };
            let session = CheckedSessionItem {
                id: target.id,
                display_path: target.display_path.clone(),
                source_path: target.source_path.clone(),
                archive_entry: target.archive_entry.clone(),
                readable_path: target.readable_path.clone(),
                duration_ms: None,
                report,
                waveform: None,
            };
            (checked, session)
        }
    }
}

fn estimate_bitrate_kbps(file_size: u64, duration_ms: u64) -> Option<u32> {
    if file_size == 0 || duration_ms == 0 {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "bitrate in kbps fits easily in u32"
    )]
    let kbps = ((file_size as f64 * 8.0) / (duration_ms as f64)).round() as u32;
    (kbps > 0).then_some(kbps)
}

fn next_id(targets: &[Target]) -> u32 {
    u32::try_from(targets.len() + 1).unwrap_or(u32::MAX)
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn is_skipped(entry: &DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();
    name.starts_with('.') || SKIPPED_NAMES.contains(&name.as_ref())
}

fn has_audio_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(is_audio_extension)
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use overtone_testkit::{Fixture, Signal, write_fixture};
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;

    use super::*;

    fn write_test_wav(path: &Path) {
        write_fixture(path, &Signal::noise(21_000.0), Fixture::Wav { bits: 16 }).unwrap();
    }

    #[test]
    fn checks_single_file_and_folder_without_library() {
        let dir = TempDir::new().unwrap();
        let loose = dir.path().join("loose.wav");
        write_test_wav(&loose);

        let folder = dir.path().join("crate");
        std::fs::create_dir(&folder).unwrap();
        write_test_wav(&folder.join("track_a.wav"));
        // Non-audio and hidden files should be ignored during folder walk.
        std::fs::write(folder.join("notes.txt"), b"hello").unwrap();
        std::fs::write(folder.join(".hidden.wav"), b"not audio").unwrap();

        let outcome = check_paths_with(
            &[loose.clone(), folder.clone()],
            &CheckOptions::default(),
            &|_| {},
        )
        .unwrap();

        assert_eq!(outcome.report.analyzed, 2);
        assert!(outcome.report.failures.is_empty());
        assert_eq!(outcome.report.items[0].display_path, "loose.wav");
        assert!(outcome.report.items[0].archive_entry.is_none());
        assert_eq!(outcome.report.items[1].display_path, "crate/track_a.wav");
        assert_eq!(outcome.session_items.len(), 2);
        assert!(outcome.session_items[0].waveform.is_some());
    }

    #[test]
    fn checks_zip_archive_and_filters_unsafe_and_junk_entries() {
        let dir = TempDir::new().unwrap();
        let wav_path = dir.path().join("source.wav");
        write_test_wav(&wav_path);
        let wav_bytes = std::fs::read(&wav_path).unwrap();

        let zip_path = dir.path().join("promo.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = SimpleFileOptions::default();

            zip.start_file("Album/01 Track.wav", opts).unwrap();
            zip.write_all(&wav_bytes).unwrap();

            zip.start_file("__MACOSX/Album/._01 Track.wav", opts)
                .unwrap();
            zip.write_all(b"junk").unwrap();

            zip.start_file("../escape.wav", opts).unwrap();
            zip.write_all(&wav_bytes).unwrap();

            zip.start_file("Album/cover.jpg", opts).unwrap();
            zip.write_all(b"not audio").unwrap();

            zip.finish().unwrap();
        }

        let extract_dir = TempDir::new().unwrap();
        let outcome = check_paths_with(
            std::slice::from_ref(&zip_path),
            &CheckOptions {
                extract_dir: Some(extract_dir.path().to_path_buf()),
                ..CheckOptions::default()
            },
            &|_| {},
        )
        .unwrap();

        assert_eq!(outcome.report.analyzed, 1);
        assert!(outcome.report.failures.is_empty());
        let item = &outcome.report.items[0];
        assert_eq!(item.display_path, "promo.zip › Album/01 Track.wav");
        assert_eq!(item.archive_entry.as_deref(), Some("Album/01 Track.wav"));
        assert_eq!(item.source_path, zip_path.to_string_lossy());
        assert!(outcome.session_items[0].readable_path.exists());
    }

    #[test]
    fn reports_invalid_archive_and_missing_path_as_failures() {
        let dir = TempDir::new().unwrap();
        let fake_zip = dir.path().join("broken.zip");
        std::fs::write(&fake_zip, b"not actually a zip").unwrap();
        let missing = dir.path().join("does-not-exist.flac");

        let outcome =
            check_paths_with(&[fake_zip, missing], &CheckOptions::default(), &|_| {}).unwrap();

        assert_eq!(outcome.report.analyzed, 0);
        assert_eq!(outcome.report.failures.len(), 2);
    }

    #[test]
    fn cancellation_stops_before_analyzing() {
        let dir = TempDir::new().unwrap();
        let wav = dir.path().join("track.wav");
        write_test_wav(&wav);

        let cancel = Arc::new(AtomicBool::new(true));
        let outcome = check_paths_with(
            &[wav],
            &CheckOptions {
                cancel: Some(cancel),
                ..CheckOptions::default()
            },
            &|_| {},
        )
        .unwrap();

        assert_eq!(outcome.report.analyzed, 0);
        assert!(outcome.report.cancelled);
    }

    #[test]
    fn checks_sevenz_archive_and_filters_junk_entries() {
        let dir = TempDir::new().unwrap();
        let wav_path = dir.path().join("source.wav");
        write_test_wav(&wav_path);

        let sevenz_path = dir.path().join("promo.7z");
        {
            let mut writer = sevenz_rust2::ArchiveWriter::create(&sevenz_path).unwrap();
            let entry = sevenz_rust2::ArchiveEntry::from_path(&wav_path, "EP/01 Track.wav".into());
            let file = std::fs::File::open(&wav_path).unwrap();
            writer.push_archive_entry(entry, Some(file)).unwrap();

            let junk_path = dir.path().join("cover.jpg");
            std::fs::write(&junk_path, b"not audio").unwrap();
            let junk_entry =
                sevenz_rust2::ArchiveEntry::from_path(&junk_path, "EP/cover.jpg".into());
            let junk_file = std::fs::File::open(&junk_path).unwrap();
            writer
                .push_archive_entry(junk_entry, Some(junk_file))
                .unwrap();

            writer.finish().unwrap();
        }

        let extract_dir = TempDir::new().unwrap();
        let outcome = check_paths_with(
            std::slice::from_ref(&sevenz_path),
            &CheckOptions {
                extract_dir: Some(extract_dir.path().to_path_buf()),
                ..CheckOptions::default()
            },
            &|_| {},
        )
        .unwrap();

        assert_eq!(outcome.report.analyzed, 1);
        assert!(outcome.report.failures.is_empty());
        let item = &outcome.report.items[0];
        assert_eq!(item.display_path, "promo.7z › EP/01 Track.wav");
        assert_eq!(item.archive_entry.as_deref(), Some("EP/01 Track.wav"));
        assert!(outcome.session_items[0].readable_path.exists());
    }

    /// Writes a `.7z` with one compression block per `(name, data, attributes)`.
    fn write_sevenz(
        path: &Path,
        methods: Vec<sevenz_rust2::EncoderConfiguration>,
        entries: &[(&str, &[u8], Option<u32>)],
    ) {
        let mut writer = sevenz_rust2::ArchiveWriter::create(path).unwrap();
        writer.set_content_methods(methods);
        for (name, data, attributes) in entries {
            let mut entry = sevenz_rust2::ArchiveEntry::new_file(name);
            if let Some(attributes) = attributes {
                entry.has_windows_attributes = true;
                entry.windows_attributes = *attributes;
            }
            writer.push_archive_entry(entry, Some(*data)).unwrap();
        }
        writer.finish().unwrap();
    }

    fn check_one(path: &PathBuf) -> CheckReport {
        check_paths_with(
            std::slice::from_ref(path),
            &CheckOptions::default(),
            &|_| {},
        )
        .unwrap()
        .report
    }

    #[test]
    fn reads_every_common_sevenz_compression_method() {
        use sevenz_rust2::EncoderMethod;
        let dir = TempDir::new().unwrap();
        let wav_path = dir.path().join("source.wav");
        write_test_wav(&wav_path);
        let wav = std::fs::read(&wav_path).unwrap();

        for method in [
            EncoderMethod::COPY,
            EncoderMethod::LZMA,
            EncoderMethod::LZMA2,
            EncoderMethod::BZIP2,
            EncoderMethod::DEFLATE,
            EncoderMethod::PPMD,
        ] {
            let path = dir.path().join("promo.7z");
            write_sevenz(&path, vec![method.into()], &[("01.wav", &wav, None)]);
            let report = check_one(&path);
            assert!(
                report.failures.is_empty(),
                "{}: {:?}",
                method.name(),
                report.failures
            );
            assert_eq!(report.analyzed, 1, "{}", method.name());
        }
    }

    #[test]
    fn names_the_corrupt_sevenz_entry_and_stops() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("promo.7z");
        write_sevenz(
            &path,
            vec![sevenz_rust2::EncoderMethod::COPY.into()],
            &[
                ("01.wav", &[1; 4096], None),
                ("02.wav", &[2; 4096], None),
                ("03.wav", &[3; 4096], None),
            ],
        );
        // The first entry's data follows the 32-byte signature header.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[32 + 100] ^= 0xff;
        std::fs::write(&path, bytes).unwrap();

        let report = check_one(&path);
        assert_eq!(report.analyzed, 0);
        assert_eq!(report.failures.len(), 1);
        let reason = &report.failures[0].reason;
        assert!(reason.contains("Couldn't extract 01.wav"), "{reason}");
    }

    #[test]
    fn explains_password_protected_sevenz_archives() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("promo.7z");
        write_sevenz(
            &path,
            vec![
                sevenz_rust2::encoder_options::AesEncoderOptions::new("secret".into()).into(),
                sevenz_rust2::EncoderMethod::LZMA2.into(),
            ],
            &[("01.wav", &[1; 4096], None)],
        );

        let report = check_one(&path);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].reason, "Archive is password-protected.");
    }

    #[test]
    fn skips_symlinks_in_sevenz_archives() {
        let dir = TempDir::new().unwrap();
        let wav_path = dir.path().join("source.wav");
        write_test_wav(&wav_path);
        let wav = std::fs::read(&wav_path).unwrap();
        let path = dir.path().join("promo.7z");
        write_sevenz(
            &path,
            vec![sevenz_rust2::EncoderMethod::LZMA2.into()],
            &[
                ("01.wav", &wav, Some((0o100_644 << 16) | 0x8000)),
                ("link.wav", b"01.wav", Some((0o120_777 << 16) | 0x8000)),
            ],
        );

        let report = check_one(&path);
        assert!(report.failures.is_empty());
        assert_eq!(report.items.len(), 1);
        assert_eq!(report.items[0].archive_entry.as_deref(), Some("01.wav"));
    }

    #[test]
    fn reports_clear_error_for_rar_archives() {
        let dir = TempDir::new().unwrap();
        let rar_path = dir.path().join("pack.rar");
        std::fs::write(&rar_path, b"Rar!\x1a\x07\x01\x00").unwrap();

        let outcome = check_paths_with(
            std::slice::from_ref(&rar_path),
            &CheckOptions::default(),
            &|_| {},
        )
        .unwrap();

        assert_eq!(outcome.report.analyzed, 0);
        assert_eq!(outcome.report.failures.len(), 1);
        assert!(
            outcome.report.failures[0]
                .reason
                .contains("RAR archives aren't supported directly")
        );
    }

    #[test]
    fn a_corrupt_zip_entry_leaves_the_others_checked() {
        let dir = TempDir::new().unwrap();
        let wav_path = dir.path().join("source.wav");
        write_test_wav(&wav_path);
        let wav = std::fs::read(&wav_path).unwrap();
        let path = dir.path().join("promo.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for name in ["01.wav", "02.wav"] {
            zip.start_file(name, stored).unwrap();
            zip.write_all(&wav).unwrap();
        }
        zip.finish().unwrap();
        // Inside the first entry's stored audio, so its CRC no longer fits.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[1000] ^= 0xff;
        std::fs::write(&path, bytes).unwrap();

        let extract_dir = TempDir::new().unwrap();
        let report = check_paths_with(
            std::slice::from_ref(&path),
            &CheckOptions {
                extract_dir: Some(extract_dir.path().to_path_buf()),
                ..CheckOptions::default()
            },
            &|_| {},
        )
        .unwrap()
        .report;
        assert_eq!(report.analyzed, 1, "{:?}", report.failures);
        assert_eq!(report.items[0].display_path, "promo.zip › 02.wav");
        assert_eq!(report.failures.len(), 1);
        assert!(report.failures[0].path.ends_with("promo.zip › 01.wav"));
        let reason = &report.failures[0].reason;
        assert!(reason.contains("Couldn't extract 01.wav"), "{reason}");
        let staged = walkdir::WalkDir::new(extract_dir.path())
            .into_iter()
            .filter(|e| e.as_ref().unwrap().file_type().is_file())
            .count();
        assert_eq!(staged, 1, "the partial file is removed");
    }
}
