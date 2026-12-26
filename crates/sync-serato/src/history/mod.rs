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

/// 2000-01-01, before any DJ app that keeps a history.
const EARLIEST: i64 = 946_684_800;

/// Tells real times from damaged ones. An impossible time would put a play
/// thousands of years away, or not fit in milliseconds at all.
struct Times {
    /// Unix seconds.
    latest: i64,
    /// Values dropped so far.
    impossible: usize,
}

impl Times {
    /// Nothing can have been played more than a day after `now`: the day
    /// allows for a clock set to the wrong zone.
    fn until(now: i64) -> Self {
        Self {
            latest: now.saturating_add(86_400),
            impossible: 0,
        }
    }

    /// `None` for no time, and for one that can't be right, which counts.
    fn check(&mut self, time: Option<i64>) -> Option<i64> {
        // Serato writes 0 or -1 for none.
        let time = positive(time)?;
        let possible = (EARLIEST..=self.latest).contains(&time);
        self.impossible += usize::from(!possible);
        possible.then_some(time)
    }

    /// Why something is missing, if anything is.
    fn damage(&self) -> Option<String> {
        match self.impossible {
            0 => None,
            1 => Some("1 time in it can't be right".to_owned()),
            n => Some(format!("{n} times in it can't be right")),
        }
    }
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
