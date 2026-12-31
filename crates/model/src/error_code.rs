//! Stable error categories shared by the CLI, the desktop app and the frontend.

use std::fmt;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Defines `ErrorCode` from one list, so each code's text is written once and
/// [`ErrorCode::ALL`] can't miss one.
macro_rules! error_codes {
    ($($(#[$meta:meta])* $name:ident => $text:literal,)+) => {
        /// A stable, machine-readable error category.
        ///
        /// The CLI's JSON output and the frontend both read these, so never
        /// change the text of an existing code.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS, Deserialize)]
        #[ts(export)]
        pub enum ErrorCode {
            $($(#[$meta])* #[serde(rename = $text)] $name,)+
        }

        impl ErrorCode {
            pub const ALL: &[Self] = &[$(Self::$name,)+];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$name => $text,)+
                }
            }
        }
    };
}

error_codes! {
    /// The suggestion was already accepted or rejected.
    AlreadyDecided => "already_decided",
    /// Apple's analysis ran and reported a failure.
    AppleAnalysis => "apple_analysis",
    /// The Apple helper process couldn't be run or understood.
    AppleHelper => "apple_helper",
    Audio => "audio",
    BackupDamaged => "backup_damaged",
    /// Another job of the same kind is already running.
    Busy => "busy",
    /// Another program changed the fields since Overtone wrote them, so none
    /// were restored.
    ChangedSince => "changed_since",
    CollectionChanged => "collection_changed",
    CollectionImport => "collection_import",
    /// The DJ app has to be closed first.
    DjAppRunning => "dj_app_running",
    ExportRefused => "export_refused",
    Ffmpeg => "ffmpeg",
    FfmpegMissing => "ffmpeg_missing",
    FieldNotAllowed => "field_not_allowed",
    Internal => "internal",
    /// The two decks of a Quick Double hold the same track.
    InvalidPair => "invalid_pair",
    InvalidRoot => "invalid_root",
    InvalidVibe => "invalid_vibe",
    /// A file, folder or server couldn't be read or written.
    Io => "io",
    Library => "library",
    LibraryBackup => "library_backup",
    NoDataDir => "no_data_dir",
    NotFound => "not_found",
    PlayHistory => "play_history",
    ProtectedPath => "protected_path",
    Rekordbox => "rekordbox",
    RekordboxDb => "rekordbox_db",
    RekordboxDbChanged => "rekordbox_db_changed",
    Restore => "restore",
    /// The files changed after the restore preview.
    RestoreChanged => "restore_changed",
    /// Some of a file's tags were restored, but not all of them exactly.
    RestoreIncomplete => "restore_incomplete",
    SchemaTooNew => "schema_too_new",
    Serato => "serato",
    Sets => "sets",
    /// The file changed or moved after the tag preview.
    StalePreview => "stale_preview",
    /// A newer request replaced this one.
    Superseded => "superseded",
    /// Another Overtone process is writing to the same DJ software data.
    SyncBusy => "sync_busy",
    /// An earlier write to the same DJ software data isn't settled.
    SyncInterrupted => "sync_interrupted",
    Traktor => "traktor",
    TraktorCollection => "traktor_collection",
    /// The feature isn't available on this device or for this track.
    Unavailable => "unavailable",
    UnsupportedFormat => "unsupported_format",
    VerificationFailed => "verification_failed",
    VibeExists => "vibe_exists",
    Worker => "worker",
    WouldReplace => "would_replace",
    WriteRefused => "write_refused",
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scripts that read the CLI's JSON and the frontend rely on this text.
    #[test]
    fn every_code_keeps_its_text() {
        let texts: Vec<&str> = ErrorCode::ALL.iter().map(|code| code.as_str()).collect();
        assert_eq!(
            texts,
            [
                "already_decided",
                "apple_analysis",
                "apple_helper",
                "audio",
                "backup_damaged",
                "busy",
                "changed_since",
                "collection_changed",
                "collection_import",
                "dj_app_running",
                "export_refused",
                "ffmpeg",
                "ffmpeg_missing",
                "field_not_allowed",
                "internal",
                "invalid_pair",
                "invalid_root",
                "invalid_vibe",
                "io",
                "library",
                "library_backup",
                "no_data_dir",
                "not_found",
                "play_history",
                "protected_path",
                "rekordbox",
                "rekordbox_db",
                "rekordbox_db_changed",
                "restore",
                "restore_changed",
                "restore_incomplete",
                "schema_too_new",
                "serato",
                "sets",
                "stale_preview",
                "superseded",
                "sync_busy",
                "sync_interrupted",
                "traktor",
                "traktor_collection",
                "unavailable",
                "unsupported_format",
                "verification_failed",
                "vibe_exists",
                "worker",
                "would_replace",
                "write_refused",
            ]
        );
        for code in ErrorCode::ALL {
            let json = serde_json::to_string(code).expect("json");
            assert_eq!(json, format!("\"{code}\""));
            assert_eq!(
                serde_json::from_str::<ErrorCode>(&json).expect("parse"),
                *code
            );
        }
    }
}
