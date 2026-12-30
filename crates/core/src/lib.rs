//! Shared high-level workflows for the Overtone desktop app and CLI.

use std::path::{Path, PathBuf};

use overtone_audio::AudioError;
use overtone_fs::FsError;
use overtone_library::{Library, LibraryError, LibrarySummary};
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
    pub fn code(&self) -> &'static str {
        match self {
            Self::Collection(_) => "collection_import",
            Self::Sets(_) => "sets",
            Self::PlayHistory(_) => "play_history",
            Self::CollectionChanged => "collection_changed",
            Self::Audio(_) => "audio",
            Self::Fs(FsError::Protected { .. })
            | Self::Library(LibraryError::Fs(FsError::Protected { .. })) => "protected_path",
            #[cfg(feature = "dj-sync")]
            Self::Serato(SeratoError::Fs(FsError::Protected { .. }))
            | Self::Rekordbox(RekordboxError::Fs(FsError::Protected { .. })) => "protected_path",
            Self::Fs(FsError::Busy) | Self::Library(LibraryError::Fs(FsError::Busy)) => "sync_busy",
            Self::Fs(FsError::Unfinished(_))
            | Self::Library(LibraryError::Fs(FsError::Unfinished(_)))
            | Self::Interrupted(_)
            | Self::OpenedPartway(_) => "sync_interrupted",
            Self::Fs(FsError::Damaged { .. })
            | Self::Library(LibraryError::Fs(FsError::Damaged { .. })) => "backup_damaged",
            Self::Fs(FsError::InUse(_)) | Self::Library(LibraryError::Fs(FsError::InUse(_))) => {
                "dj_app_running"
            }
            Self::Fs(_) | Self::Library(LibraryError::Fs(_)) => "io",
            Self::Restore(_) => "restore",
            Self::RestoreChanged => "restore_changed",
            Self::Library(LibraryError::NotFound { .. } | LibraryError::NotFoundByName { .. }) => {
                "not_found"
            }
            Self::Library(LibraryError::InvalidVibe(_)) => "invalid_vibe",
            Self::Library(LibraryError::VibeExists(_)) => "vibe_exists",
            Self::Library(LibraryError::SchemaTooNew { .. }) => "schema_too_new",
            Self::Library(LibraryError::FieldNotAllowed { .. }) => "field_not_allowed",
            Self::Library(LibraryError::WouldReplace { .. }) => "would_replace",
            Self::Library(LibraryError::SuggestionDecided { .. }) => "already_decided",
            Self::Library(LibraryError::Backup(_)) => "library_backup",
            Self::Library(_) => "library",
            #[cfg(feature = "dj-sync")]
            Self::Serato(SeratoError::SeratoRunning)
            | Self::Rekordbox(RekordboxError::AppRunning | RekordboxError::AgentRunning)
            | Self::Traktor(TraktorError::AppRunning) => "dj_app_running",
            #[cfg(feature = "dj-sync")]
            Self::Traktor(TraktorError::NoCollection(_) | TraktorError::SeveralCollections(_)) => {
                "traktor_collection"
            }
            #[cfg(feature = "dj-sync")]
            Self::Rekordbox(RekordboxError::Stale(_)) => "rekordbox_db_changed",
            #[cfg(feature = "dj-sync")]
            Self::Rekordbox(
                RekordboxError::Db(_)
                | RekordboxError::NotMasterDb(_)
                | RekordboxError::AmbiguousCategory(_)
                | RekordboxError::Unsupported(_)
                | RekordboxError::VerifyFailed(_),
            ) => "rekordbox_db",
            #[cfg(feature = "dj-sync")]
            Self::Serato(_) => "serato",
            #[cfg(feature = "dj-sync")]
            Self::Rekordbox(_) => "rekordbox",
            #[cfg(feature = "dj-sync")]
            Self::Traktor(_) => "traktor",
            Self::Ffmpeg(
                overtone_ffmpeg::FfmpegError::NotFound | overtone_ffmpeg::FfmpegError::NotBundled,
            ) => "ffmpeg_missing",
            Self::Ffmpeg(_) => "ffmpeg",
            #[cfg(feature = "desktop-workflows")]
            Self::Apple(overtone_apple_helper::HelperError::Command { .. }) => "apple_analysis",
            #[cfg(feature = "desktop-workflows")]
            Self::Apple(_) => "apple_helper",
            Self::NoDataDir => "no_data_dir",
            Self::InvalidRoot { .. } => "invalid_root",
            Self::Worker(_) => "worker",
            Self::ExportRefused(_) => "export_refused",
        }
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

/// File modification time as stored in `tracks.modified_at`.
pub(crate) fn modified_millis(metadata: &std::fs::Metadata) -> overtone_model::UnixMillis {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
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
    fn error_codes_are_stable() {
        let err = CoreError::from(LibraryError::VibeExists("Dubs".into()));
        assert_eq!(err.code(), "vibe_exists");
        assert_eq!(
            CoreError::from(LibraryError::Fs(FsError::Protected {
                path: PathBuf::from("/protected/lib.sqlite"),
                root: PathBuf::from("/protected"),
            }))
            .code(),
            "protected_path"
        );
        assert_eq!(CoreError::NoDataDir.code(), "no_data_dir");
        #[cfg(feature = "dj-sync")]
        {
            assert_eq!(
                CoreError::from(SeratoError::SeratoRunning).code(),
                "dj_app_running"
            );
            assert_eq!(
                CoreError::from(TraktorError::AppRunning).code(),
                "dj_app_running"
            );
            assert_eq!(
                CoreError::from(TraktorError::SeveralCollections(Vec::new())).code(),
                "traktor_collection"
            );
            assert_eq!(
                CoreError::from(RekordboxError::AgentRunning).code(),
                "dj_app_running"
            );
            assert_eq!(
                CoreError::from(RekordboxError::AmbiguousCategory(2)).code(),
                "rekordbox_db"
            );
            assert_eq!(
                CoreError::from(RekordboxError::Stale(PathBuf::from("master.db"))).code(),
                "rekordbox_db_changed"
            );
        }
    }
}
