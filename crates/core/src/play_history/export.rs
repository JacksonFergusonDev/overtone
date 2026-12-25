//! History tables as CSV.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::plays::{History, HistoryQuery};
use super::report::PlayedSong;
use crate::CoreError;
use crate::library::Library;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HistoryTable {
    /// Every entry, counted or not.
    Entries,
    /// Only entries that count.
    Plays,
    Sets,
    Tracks,
    Artists,
    Pairs,
}

impl HistoryTable {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Entries => "entries",
            Self::Plays => "plays",
            Self::Sets => "sets",
            Self::Tracks => "tracks",
            Self::Artists => "artists",
            Self::Pairs => "pairs",
        }
    }
}

struct Csv(String);

impl Csv {
    fn new(header: &[&str]) -> Self {
        let mut csv = Self(String::new());
        csv.row(header.iter().map(|name| (*name).to_owned()));
        csv
    }

    fn row(&mut self, cells: impl IntoIterator<Item = String>) {
        for (at, cell) in cells.into_iter().enumerate() {
            if at > 0 {
                self.0.push(',');
            }
            if cell.contains([',', '"', '\n', '\r']) {
                self.0.push('"');
                self.0.push_str(&cell.replace('"', "\"\""));
                self.0.push('"');
            } else {
                self.0.push_str(&cell);
            }
        }
        self.0.push_str("\r\n");
    }
}

/// Text from a tag or a file name. A spreadsheet runs a cell that starts like
/// a formula, so one gets an apostrophe in front, which makes it text again.
fn words(text: Option<String>) -> String {
    match text {
        Some(text) if text.starts_with(['=', '+', '-', '@', '\t', '\r']) => format!("'{text}"),
        text => text.unwrap_or_default(),
    }
}

fn cell<T: ToString>(value: Option<T>) -> String {
    value.map_or_default(|v| v.to_string())
}

/// The JSON name of an enum value.
fn name<T: Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn song(song: &PlayedSong) -> [String; 3] {
    [
        words(Some(song.title.clone())),
        words(song.artist.clone()),
        cell(song.track_id.map(|id| id.0)),
    ]
}

impl History {
    /// One table as CSV, with the same rules and filters as the page.
    pub fn csv(
        &self,
        library: &Library,
        query: &HistoryQuery,
        table: HistoryTable,
    ) -> Result<String, CoreError> {
        let csv = match table {
            HistoryTable::Entries | HistoryTable::Plays => {
                let mut csv = Csv::new(&[
                    "date",
                    "time",
                    "loaded_at_ms",
                    "seconds_on_deck",
                    "deck",
                    "controller",
                    "title",
                    "artist",
                    "album",
                    "genre",
                    "bpm",
                    "key",
                    "path",
                    "marked_played",
                    "not_counted",
                    "set",
                    "match",
                    "track_id",
                ]);
                let plays_only = table == HistoryTable::Plays;
                for row in self.log(query)? {
                    if plays_only && row.not_counted.is_some() {
                        continue;
                    }
                    csv.row([
                        row.date,
                        row.time,
                        row.loaded_at.to_string(),
                        cell(row.on_deck_seconds),
                        cell(Some(row.deck).filter(|deck| *deck > 0)),
                        words(row.device),
                        words(row.title),
                        words(row.artist),
                        words(row.album),
                        words(row.genre),
                        cell(row.bpm),
                        words(row.musical_key),
                        words(row.path),
                        cell(row.marked_played),
                        row.not_counted.map_or_default(name),
                        cell(row.set),
                        row.method.as_str().to_owned(),
                        cell(row.track_id.map(|id| id.0)),
                    ]);
                }
                csv
            }
            HistoryTable::Sets => {
                let mut csv = Csv::new(&[
                    "set",
                    "date",
                    "start",
                    "controller",
                    "label",
                    "plays",
                    "tracks",
                    "minutes_playing_estimate",
                    "median_seconds_between_loads",
                    "mixed",
                    "lowest_bpm",
                    "highest_bpm",
                    "key_changes",
                    "near_key_changes",
                    "new_tracks",
                    "start_of_record",
                    "shared_with_previous",
                ]);
                for set in self.report(library, query)?.sets {
                    csv.row([
                        set.id.to_string(),
                        set.date,
                        set.start,
                        words(set.device),
                        set.label.map_or_default(name),
                        set.plays.to_string(),
                        set.tracks.to_string(),
                        (set.playing_ms / 60_000).to_string(),
                        cell(set.pace_seconds),
                        set.mixed.to_string(),
                        cell(set.bpm_low),
                        cell(set.bpm_high),
                        set.key_changes.to_string(),
                        set.key_changes_near.to_string(),
                        set.new_tracks.to_string(),
                        set.early.to_string(),
                        cell(set.shared_with_previous),
                    ]);
                }
                csv
            }
            HistoryTable::Tracks => {
                let mut csv = Csv::new(&[
                    "title",
                    "artist",
                    "track_id",
                    "plays",
                    "sets",
                    "first_played",
                    "last_played",
                    "busiest_month",
                    "bpm",
                    "key",
                    "quality_flag",
                ]);
                for track in self.report(library, query)?.tracks {
                    csv.row(song(&track.song).into_iter().chain([
                        track.plays.to_string(),
                        track.sets.to_string(),
                        track.first_date,
                        track.last_date,
                        cell(track.busiest_month),
                        cell(track.bpm),
                        cell(track.musical_key),
                        track.flagged.map_or_default(name),
                    ]));
                }
                csv
            }
            HistoryTable::Artists => {
                let mut csv = Csv::new(&[
                    "artist",
                    "plays",
                    "tracks",
                    "sets",
                    "first_played",
                    "last_played",
                ]);
                for artist in self.report(library, query)?.artists {
                    csv.row([
                        words(Some(artist.artist)),
                        artist.plays.to_string(),
                        artist.tracks.to_string(),
                        artist.sets.to_string(),
                        artist.first_date,
                        artist.last_date,
                    ]);
                }
                csv
            }
            HistoryTable::Pairs => {
                let mut csv = Csv::new(&[
                    "from_title",
                    "from_artist",
                    "from_track_id",
                    "to_title",
                    "to_artist",
                    "to_track_id",
                    "sets",
                    "sets_with_both",
                ]);
                for pair in self.report(library, query)?.transitions.pairs {
                    csv.row(
                        song(&pair.from)
                            .into_iter()
                            .chain(song(&pair.to))
                            .chain([pair.sets.to_string(), pair.sets_with_both.to_string()]),
                    );
                }
                csv
            }
        };
        Ok(csv.0)
    }
}
