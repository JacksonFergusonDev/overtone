//! Serato's play history, read-only.
//!
//! Serato DJ 4 keeps it in `master.sqlite` ([`read_history_database`]).
//! Serato DJ 3 and earlier write one `.session` file per app launch and list
//! them in `history.database` ([`read_session_files`]). Serato DJ 4 imports
//! the older files, but drops each session's UTC offset and controller.
//!
//! An entry records when a track was loaded and when its deck was next
//! loaded. Neither says when it was heard. See
//! `engineering/decisions/play-history.md` for how that was checked.

mod database;
#[cfg(any(test, feature = "fixture"))]
pub mod fixture;
mod session_files;

pub use database::{has_history, history_is_intact, read_history_database};
pub use session_files::{HISTORY_DIR, SessionFiles, read_session_files};

/// One Serato session: from opening the app to closing it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HistorySession {
    /// Unix seconds, UTC.
    pub started_at: i64,
    pub ended_at: Option<i64>,
    /// Seconds east of UTC, which only the older files record.
    pub utc_offset: Option<i32>,
    /// The controller's name.
    pub device: Option<String>,
    /// In the order they were loaded.
    pub entries: Vec<HistoryEntry>,
}

/// One track loaded onto a deck, with the tags it had then.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HistoryEntry {
    /// Unix seconds, UTC.
    pub loaded_at: i64,
    /// When the deck was next loaded, or the session ended.
    pub released_at: Option<i64>,
    pub deck: Option<i64>,
    /// Serato's own played mark.
    pub marked_played: bool,
    /// Absolute path. `None` for a streamed track.
    pub path: Option<String>,
    pub file_name: Option<String>,
    /// Such as `streaming://tidal/123`.
    pub stream_uri: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub file_size: Option<i64>,
    pub duration_ms: Option<i64>,
}

fn clean(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}

fn positive(value: Option<i64>) -> Option<i64> {
    value.filter(|v| *v > 0)
}

/// The part after the last separator, for either platform's paths.
fn file_name_of(path: &str) -> Option<String> {
    clean(path.rsplit(['/', '\\']).next().map(str::to_owned))
}

#[cfg(test)]
mod tests;
