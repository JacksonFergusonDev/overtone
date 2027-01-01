//! Shared high-level workflows for the Overtone desktop app and CLI.

use std::path::{Path, PathBuf};

use overtone_audio::AudioError;
use overtone_fs::FsError;
use overtone_library::{Library, LibraryError, LibrarySummary};
use overtone_model::ErrorCode;
#[cfg(feature = "dj-sync")]
use overtone_sync_rekordbox::RekordboxError;
#[cfg(feature = "dj-sync")]
use overtone_sync_serato::SeratoError;
#[cfg(feature = "dj-sync")]
use overtone_sync_traktor::TraktorError;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use ts_rs::TS;

#[cfg(feature = "desktop-workflows")]
pub mod apple;
pub mod audit;
#[cfg(feature = "desktop-workflows")]
pub mod backups;
#[cfg(feature = "desktop-workflows")]
pub mod beat_cache;
#[cfg(feature = "desktop-workflows")]
pub mod beat_fusion;
#[cfg(feature = "desktop-workflows")]
pub mod check;
#[cfg(feature = "desktop-workflows")]
pub mod collection_import;
#[cfg(feature = "desktop-workflows")]
pub mod convert;
#[cfg(feature = "desktop-workflows")]
pub mod dj_sets;
#[cfg(feature = "dj-sync")]
pub mod dj_write;
#[cfg(feature = "desktop-workflows")]
pub mod duplicates;
#[cfg(feature = "desktop-workflows")]
pub mod export;
#[cfg(feature = "desktop-workflows")]
mod genre;
#[cfg(feature = "desktop-workflows")]
pub mod health;
#[cfg(feature = "desktop-workflows")]
pub mod identify;
pub mod import_check;
#[cfg(feature = "desktop-workflows")]
pub mod integrity;
#[cfg(feature = "dj-sync")]
pub mod key_bpm;
#[cfg(feature = "desktop-workflows")]
pub mod lookup;
#[cfg(feature = "desktop-workflows")]
pub mod music_map;
#[cfg(feature = "desktop-workflows")]
pub mod music_pass;
#[cfg(feature = "dj-sync")]
pub mod play_history;
#[cfg(feature = "desktop-workflows")]
pub mod players;
#[cfg(feature = "desktop-workflows")]
pub mod quick_double;
#[cfg(feature = "dj-sync")]
pub mod rekordbox_db;
#[cfg(feature = "dj-sync")]
mod rekordbox_parked;
#[cfg(feature = "dj-sync")]
pub mod restore;
pub mod scan;
#[cfg(feature = "dj-sync")]
pub mod sync;
#[cfg(feature = "desktop-workflows")]
mod tag_restore;
#[cfg(feature = "desktop-workflows")]
pub mod tags;
#[cfg(feature = "dj-sync")]
pub mod traktor;
#[cfg(any(feature = "dj-sync", feature = "desktop-workflows"))]
pub mod vibe_tree;
#[cfg(feature = "desktop-workflows")]
pub mod writeback;

pub use overtone_ffmpeg as ffmpeg;
pub use overtone_fs as fs;
pub use overtone_library as library;
pub use overtone_model as model;

/// Unified error type across core Overtone workflows.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error(transparent)]
    Fs(#[from] FsError),
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[cfg(feature = "dj-sync")]
    #[error(transparent)]
    Serato(#[from] SeratoError),
    #[cfg(feature = "dj-sync")]
    #[error(transparent)]
    Rekordbox(#[from] RekordboxError),
    #[cfg(feature = "dj-sync")]
    #[error(transparent)]
    Traktor(#[from] TraktorError),
    #[error(transparent)]
    Ffmpeg(#[from] overtone_ffmpeg::FfmpegError),
    #[cfg(feature = "desktop-workflows")]
    #[error(transparent)]
    Apple(#[from] overtone_apple_helper::HelperError),
    #[cfg(feature = "desktop-workflows")]
    #[error(transparent)]
    Identify(#[from] overtone_identify::IdentifyError),
    #[error("couldn't find a folder for Overtone's data; set OVERTONE_DATA_DIR")]
    NoDataDir,
    #[error("can't add {path} as a library folder: {reason}")]
    InvalidRoot { path: PathBuf, reason: String },
    #[error("couldn't start worker threads: {0}")]
    Worker(String),
    /// A player export whose check found problems with the drive or folder.
    #[error("{0}")]
    ExportRefused(String),
    #[error("{0}")]
    Collection(String),
    #[error("{0}")]
    Sets(String),
    #[error("{0}")]
    PlayHistory(String),
    #[error("The collection or library changed. Refresh the preview and review it again.")]
    CollectionChanged,
    /// An earlier write to the same DJ software data that isn't settled yet.
    #[error("{0}")]
    Interrupted(String),
    /// The DJ app opened, or wrote to its files, in the middle of a write.
    #[error("{0}")]
    OpenedPartway(String),
    /// Why a backup can't be restored.
    #[error("{0}")]
    Restore(String),
    #[error("The files changed after the preview, so nothing was restored. Preview it again.")]
    RestoreChanged,
}

impl CoreError {
    /// Stable, machine-readable error category for the CLI's JSON output and
    /// the desktop app.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Collection(_) => ErrorCode::CollectionImport,
            Self::Sets(_) => ErrorCode::Sets,
            Self::PlayHistory(_) => ErrorCode::PlayHistory,
            Self::CollectionChanged => ErrorCode::CollectionChanged,
            Self::Fs(err)
            | Self::Library(LibraryError::Fs(err))
            | Self::Audio(AudioError::Fs(err)) => fs_code(err),
            #[cfg(feature = "dj-sync")]
            Self::Serato(SeratoError::Fs(err)) | Self::Rekordbox(RekordboxError::Fs(err)) => {
                fs_code(err)
            }
            Self::Audio(_) => ErrorCode::Audio,
            Self::Interrupted(_) | Self::OpenedPartway(_) => ErrorCode::SyncInterrupted,
            Self::Restore(_) => ErrorCode::Restore,
            Self::RestoreChanged => ErrorCode::RestoreChanged,
            Self::Library(LibraryError::NotFound { .. } | LibraryError::NotFoundByName { .. }) => {
                ErrorCode::NotFound
            }
            Self::Library(LibraryError::InvalidVibe(_)) => ErrorCode::InvalidVibe,
            Self::Library(LibraryError::VibeExists(_)) => ErrorCode::VibeExists,
            Self::Library(LibraryError::InvalidBlockName(_)) => ErrorCode::InvalidBlock,
            Self::Library(LibraryError::BlockExists(_)) => ErrorCode::BlockExists,
            Self::Library(LibraryError::SetPlanExists(_)) => ErrorCode::SetPlanExists,
            Self::Library(LibraryError::SchemaTooNew { .. }) => ErrorCode::SchemaTooNew,
            Self::Library(LibraryError::FieldNotAllowed { .. }) => ErrorCode::FieldNotAllowed,
            Self::Library(LibraryError::WouldReplace { .. }) => ErrorCode::WouldReplace,
            Self::Library(LibraryError::SuggestionDecided { .. }) => ErrorCode::AlreadyDecided,
            Self::Library(LibraryError::Backup(_)) => ErrorCode::LibraryBackup,
            Self::Library(_) => ErrorCode::Library,
            #[cfg(feature = "dj-sync")]
            Self::Serato(SeratoError::SeratoRunning)
            | Self::Rekordbox(RekordboxError::AppRunning | RekordboxError::AgentRunning)
            | Self::Traktor(TraktorError::AppRunning) => ErrorCode::DjAppRunning,
            #[cfg(feature = "dj-sync")]
            Self::Traktor(TraktorError::NoCollection(_) | TraktorError::SeveralCollections(_)) => {
                ErrorCode::TraktorCollection
            }
            #[cfg(feature = "dj-sync")]
            Self::Rekordbox(RekordboxError::Stale(_)) => ErrorCode::RekordboxDbChanged,
            #[cfg(feature = "dj-sync")]
            Self::Rekordbox(
                RekordboxError::Db(_)
                | RekordboxError::NotMasterDb(_)
                | RekordboxError::AmbiguousCategory(_)
                | RekordboxError::Unsupported(_)
                | RekordboxError::VerifyFailed(_),
            ) => ErrorCode::RekordboxDb,
            #[cfg(feature = "dj-sync")]
            Self::Serato(_) => ErrorCode::Serato,
            #[cfg(feature = "dj-sync")]
            Self::Rekordbox(_) => ErrorCode::Rekordbox,
            #[cfg(feature = "dj-sync")]
            Self::Traktor(_) => ErrorCode::Traktor,
            Self::Ffmpeg(
                overtone_ffmpeg::FfmpegError::NotFound | overtone_ffmpeg::FfmpegError::NotBundled,
            ) => ErrorCode::FfmpegMissing,
            Self::Ffmpeg(_) => ErrorCode::Ffmpeg,
            #[cfg(feature = "desktop-workflows")]
            Self::Apple(overtone_apple_helper::HelperError::Command { .. }) => {
                ErrorCode::AppleAnalysis
            }
            #[cfg(feature = "desktop-workflows")]
            Self::Apple(_) => ErrorCode::AppleHelper,
            #[cfg(feature = "desktop-workflows")]
            Self::Identify(err) => match err {
                overtone_identify::IdentifyError::Off => ErrorCode::Unavailable,
                overtone_identify::IdentifyError::Wait { .. } => ErrorCode::RateLimited,
                _ => ErrorCode::Identify,
            },
            Self::NoDataDir => ErrorCode::NoDataDir,
            Self::InvalidRoot { .. } => ErrorCode::InvalidRoot,
            Self::Worker(_) => ErrorCode::Worker,
            Self::ExportRefused(_) => ErrorCode::ExportRefused,
        }
    }
}

/// The code for a guarded file operation that failed, whichever error wraps it.
fn fs_code(err: &FsError) -> ErrorCode {
    match err {
        FsError::Protected { .. } => ErrorCode::ProtectedPath,
        FsError::Busy => ErrorCode::SyncBusy,
        FsError::InUse(_) => ErrorCode::DjAppRunning,
        FsError::Unfinished(_) => ErrorCode::SyncInterrupted,
        FsError::Damaged { .. } => ErrorCode::BackupDamaged,
        FsError::Changed { .. } | FsError::Io { .. } => ErrorCode::Io,
    }
}

/// Resolves the library database path: `explicit` if given, otherwise the
/// shared default in the app data folder.
pub fn library_path(explicit: Option<&Path>) -> Result<PathBuf, CoreError> {
    match explicit {
        Some(path) => Ok(path.to_path_buf()),
        None => overtone_fs::paths::default_library_path().ok_or(CoreError::NoDataDir),
    }
}

/// Opens (creating if needed) the library at `explicit` or the default path.
pub fn open_library(explicit: Option<&Path>) -> Result<(Library, PathBuf), CoreError> {
    let path = library_path(explicit)?;
    let library = Library::open(&path)?;
    Ok((library, path))
}

/// Diagnostic snapshot returned by both the CLI and desktop shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct AppStatus {
    pub version: String,
    pub library_path: String,
    pub library: LibrarySummary,
}

/// Returns current status for an open library.
pub fn status(library: &Library, library_path: &Path) -> Result<AppStatus, CoreError> {
    Ok(AppStatus {
        version: env!("CARGO_PKG_VERSION").to_string(),
        library_path: library_path.display().to_string(),
        library: library.summary()?,
    })
}

/// File modification time as stored in `tracks.modified_at`, or 0 when the
/// file system doesn't report one.
pub fn modified_millis(metadata: &std::fs::Metadata) -> overtone_model::UnixMillis {
    metadata.modified().map_or(0, overtone_model::unix_millis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn opens_explicit_library_and_reports_status() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("lib.sqlite");
        let (library, opened) = open_library(Some(&path)).expect("open");
        assert_eq!(opened, path);
        let report = status(&library, &opened).expect("status");
        assert_eq!(report.library.track_count, 0);
        assert_eq!(report.library_path, path.display().to_string());
    }

    #[test]
    fn status_counts_tracks_in_a_temp_library() {
        let temp = overtone_testkit::TempLibrary::new();
        let path = temp.add_fixture(
            "tone",
            &overtone_testkit::Signal::cd(16_000.0),
            overtone_testkit::Fixture::Wav { bits: 16 },
        );
        temp.library
            .upsert_scanned(&library::ScannedTrack {
                path: path.display().to_string(),
                file_size: std::fs::metadata(&path).expect("stat").len(),
                ..library::ScannedTrack::default()
            })
            .expect("insert");
        let report = status(&temp.library, &temp.library_path).expect("status");
        assert_eq!(report.library.track_count, 1);
    }

    #[test]
    fn a_file_error_has_one_code_whatever_wraps_it() {
        type Make = fn(PathBuf) -> FsError;
        type Wrap = fn(FsError) -> CoreError;
        let path = || PathBuf::from("/data/file");
        let cases: [(Make, ErrorCode); 7] = [
            (
                |path| FsError::Protected {
                    root: path.clone(),
                    path,
                },
                ErrorCode::ProtectedPath,
            ),
            (|_| FsError::Busy, ErrorCode::SyncBusy),
            (|_| FsError::InUse("open".into()), ErrorCode::DjAppRunning),
            (
                |_| FsError::Unfinished(Box::new(FsError::Busy)),
                ErrorCode::SyncInterrupted,
            ),
            (|path| FsError::Damaged { path }, ErrorCode::BackupDamaged),
            (|path| FsError::Changed { path }, ErrorCode::Io),
            (
                |path| FsError::io(path, std::io::Error::other("full")),
                ErrorCode::Io,
            ),
        ];
        let wrappers: &[(&str, Wrap)] = &[
            ("none", CoreError::Fs),
            ("library", |err| LibraryError::Fs(err).into()),
            ("audio", |err| AudioError::Fs(err).into()),
            #[cfg(feature = "dj-sync")]
            ("serato", |err| SeratoError::Fs(err).into()),
            #[cfg(feature = "dj-sync")]
            ("rekordbox", |err| RekordboxError::Fs(err).into()),
        ];
        for (make, code) in cases {
            for (name, wrap) in wrappers {
                let err = wrap(make(path()));
                assert_eq!(err.code(), code, "{name}: {err:?}");
            }
        }
    }

    #[test]
    fn error_codes_are_stable() {
        let err = CoreError::from(LibraryError::VibeExists("Dubs".into()));
        assert_eq!(err.code(), ErrorCode::VibeExists);
        assert_eq!(
            CoreError::from(LibraryError::Fs(FsError::Protected {
                path: PathBuf::from("/protected/lib.sqlite"),
                root: PathBuf::from("/protected"),
            }))
            .code(),
            ErrorCode::ProtectedPath
        );
        assert_eq!(CoreError::NoDataDir.code(), ErrorCode::NoDataDir);
        #[cfg(feature = "dj-sync")]
        {
            assert_eq!(
                CoreError::from(SeratoError::StalePlan("plan again".into())).code(),
                ErrorCode::Serato
            );
            assert_eq!(
                CoreError::from(SeratoError::SeratoRunning).code(),
                ErrorCode::DjAppRunning
            );
            assert_eq!(
                CoreError::from(TraktorError::AppRunning).code(),
                ErrorCode::DjAppRunning
            );
            assert_eq!(
                CoreError::from(TraktorError::SeveralCollections(Vec::new())).code(),
                ErrorCode::TraktorCollection
            );
            assert_eq!(
                CoreError::from(RekordboxError::AgentRunning).code(),
                ErrorCode::DjAppRunning
            );
            assert_eq!(
                CoreError::from(RekordboxError::AmbiguousCategory(2)).code(),
                ErrorCode::RekordboxDb
            );
            assert_eq!(
                CoreError::from(RekordboxError::Stale(PathBuf::from("master.db"))).code(),
                ErrorCode::RekordboxDbChanged
            );
        }
    }
}
