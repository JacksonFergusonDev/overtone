use overtone_core::CoreError;
use overtone_core::model::ErrorCode;
use serde::Serialize;
use ts_rs::TS;

/// Error returned by every Tauri command, serialized as
/// `{ "code": "...", "message": "..." }` for the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CommandError {
    /// Stable category the UI can branch on (see `CoreError::code`).
    pub code: ErrorCode,
    /// Human-readable explanation to show the DJ.
    pub message: String,
}

impl CommandError {
    /// Another job of the same kind is already running.
    pub fn busy(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::Busy,
            message: message.into(),
        }
    }

    /// A file or folder couldn't be read or written.
    pub fn io(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::Io,
            message: message.into(),
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::Internal,
            message: message.into(),
        }
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::Unavailable,
            message: message.into(),
        }
    }
}

impl From<&CoreError> for CommandError {
    fn from(err: &CoreError) -> Self {
        Self {
            code: err.code(),
            message: err.to_string(),
        }
    }
}

impl From<CoreError> for CommandError {
    fn from(err: CoreError) -> Self {
        Self::from(&err)
    }
}

impl From<overtone_core::library::LibraryError> for CommandError {
    fn from(err: overtone_core::library::LibraryError) -> Self {
        Self::from(CoreError::from(err))
    }
}
