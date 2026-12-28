//! Play history: what was played, when, and what it says.
//!
//! [`import()`] stores what Serato recorded. [`History::load`] reads it back
//! and matches it to the library's tracks, and its methods work out plays,
//! sets and statistics for a [`HistoryQuery`]. Automatic matches are computed on each read, and
//! the page, the CLI and the exports all call the same methods, so they can't
//! disagree. The rules and what was measured to choose them are in
//! `engineering/decisions/play-history.md`.

mod export;
mod import;
mod matching;
mod plays;
mod reconciliation;
mod report;
mod stats;

pub use export::HistoryTable;
pub use import::{
    HistoryImportReport, HistoryImportSource, HistoryImportStatus, HistorySources, import, refresh,
};
pub use jiff::tz::TimeZone;
pub use matching::MatchMethod;
pub use overtone_library::SetLabel;
pub use plays::{History, HistoryQuery, NotCounted, PlayRules, SetFilter};
pub use reconciliation::*;
pub use report::*;

use overtone_library::Library;
use overtone_model::UnixMillis;

use crate::CoreError;

/// The time to record for an import made now.
pub fn now_millis() -> UnixMillis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

/// Labels a set, or clears its label.
pub fn label_set(
    library: &Library,
    history: &History,
    query: &HistoryQuery,
    set: i64,
    label: Option<SetLabel>,
) -> Result<(), CoreError> {
    let entries = history
        .entries_of_set(query.rules, set)
        .ok_or_else(|| CoreError::PlayHistory(format!("there is no set {set}")))?;
    library.label_play_history_entries(&entries, label)?;
    Ok(())
}

#[cfg(test)]
mod tests;
