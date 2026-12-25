//! What the statistics are called and hold. [`super::stats`] works them out.

use overtone_library::SetLabel;
use overtone_model::{QualityVerdict, TrackId, UnixMillis, VibeId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::matching::MatchMethod;
use super::plays::{HistoryQuery, NotCounted};

/// Below these a statistic is a count, not a claim.
pub mod minimum {
    /// Plays before saying how concentrated they are.
    pub const CONCENTRATION_PLAYS: usize = 50;
    /// Changes with both keys, or both BPMs.
    pub const CHANGES: usize = 30;
    /// Changes with both keys before the full matrix is worth reading.
    pub const MATRIX_CHANGES: usize = 100;
    /// Sets a pair must appear in.
    pub const PAIR_SETS: usize = 3;
    /// Sets a track must be in before its absence means anything.
    pub const REGULAR_SETS: usize = 5;
    /// Sets since a regular was last played.
    pub const SETS_SINCE: usize = 15;
    /// Tracks in a vibe.
    pub const VIBE_TRACKS: usize = 10;
    /// Sets before their times of day are worth a chart.
    pub const CLOCK_SETS: usize = 20;
    /// Sets at the start of the record, when every track looks new.
    pub const EARLY_SETS: usize = 10;
    /// Later sets before giving one share of new tracks.
    pub const FRESH_SETS: usize = 5;
    /// New tracks followed for 90 days.
    pub const FOLLOWED_TRACKS: usize = 30;
    /// Plays of one track before naming its busiest month.
    pub const PEAK_PLAYS: usize = 5;
    /// Share of plays, and of the library, that must have a value.
    pub const COVERAGE: f64 = 0.5;
}

/// Everything the History page shows for one query.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayHistoryReport {
    pub query: HistoryQuery,
    pub record: HistoryRecord,
    pub totals: HistoryTotals,
    /// Every month from the first to the last, empty ones included.
    pub months: Vec<HistoryMonth>,
    /// Days with a play.
    pub days: Vec<HistoryDay>,
    /// Most played first.
    pub tracks: Vec<PlayedTrack>,
    /// Most played first.
    pub artists: Vec<PlayedArtist>,
    /// Newest first.
    pub sets: Vec<PlayedSet>,
    /// Every set labeled ignored, so the label can be taken off again.
    pub ignored_sets: Vec<PlayedSet>,
    pub not_lately: Vec<NotLately>,
    /// Library tracks with no play in this query, missing files left out.
    pub never_played: Vec<TrackId>,
    pub quality: PlayedQuality,
    pub vibes: VibeUse,
    pub transitions: Transitions,
    pub together: Together,
    pub concentration: Option<Concentration>,
    pub freshness: Freshness,
    pub similarity: SetSimilarity,
    pub owned: Vec<PlayedAndOwned>,
    pub clock: SetClock,
    /// Plays by deck. Deck 0 is unknown.
    pub decks: Vec<HistoryBin>,
    /// Seconds between consecutive loads in a set.
    pub pace: Vec<HistoryBin>,
}

/// The whole history, before any filter.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistoryRecord {
    pub sources: Vec<HistorySourceInfo>,
    pub sessions: usize,
    pub entries: usize,
    pub first_date: Option<String>,
    pub last_date: Option<String>,
    /// Entries that count as plays under the query's rules.
    pub counted: usize,
    /// Entries that don't, by reason.
    pub not_counted: Vec<NotCountedEntries>,
    pub matching: Vec<MatchedEntries>,
    /// Time on deck of every entry marked played.
    pub on_deck: Vec<HistoryBin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistorySourceInfo {
    pub path: String,
    pub imported_at: UnixMillis,
    /// What couldn't be read there last time.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct NotCountedEntries {
    pub reason: NotCounted,
    pub entries: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct MatchedEntries {
    pub method: MatchMethod,
    pub entries: usize,
    /// Of those, plays in this query.
    pub plays: usize,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistoryTotals {
    pub plays: usize,
    pub tracks: usize,
    pub artists: usize,
    pub sets: usize,
    pub mixed_sets: usize,
    pub plays_in_sets: usize,
    /// An estimate, from the gaps between plays.
    pub playing_ms: i64,
    pub played_once: usize,
    /// Plays matched to a library track.
    pub matched_plays: usize,
    pub streamed_plays: usize,
    pub first_date: Option<String>,
    pub last_date: Option<String>,
    /// Median seconds between consecutive loads in a set.
    pub pace_seconds: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistoryMonth {
    /// `YYYY-MM`.
    pub month: String,
    pub plays: usize,
    pub sets: usize,
    pub playing_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistoryDay {
    pub date: String,
    pub plays: usize,
}

/// A track, in the library or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayedSong {
    /// Identifies it to `history show` and the page.
    pub key: String,
    pub track_id: Option<TrackId>,
    pub title: String,
    pub artist: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayedTrack {
    pub song: PlayedSong,
    pub plays: usize,
    pub sets: usize,
    pub first_date: String,
    pub last_date: String,
    /// The month with the most plays, once there are enough to tell.
    pub busiest_month: Option<String>,
    pub bpm: Option<f64>,
    /// Camelot notation.
    pub musical_key: Option<String>,
    /// An automated verdict nobody has reviewed.
    pub flagged: Option<QualityVerdict>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayedArtist {
    pub artist: String,
    pub plays: usize,
    pub tracks: usize,
    pub sets: usize,
    pub first_date: String,
    pub last_date: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayedSet {
    pub id: i64,
    pub date: String,
    /// `HH:MM`, where it was played.
    pub start: String,
    pub device: Option<String>,
    pub label: Option<SetLabel>,
    pub plays: usize,
    pub tracks: usize,
    pub playing_ms: i64,
    pub pace_seconds: Option<f64>,
    /// At least half the changes went to another deck.
    pub mixed: bool,
    pub bpm_low: Option<f64>,
    pub bpm_high: Option<f64>,
    /// Changes where both keys are known, and those that kept to a
    /// neighboring key.
    pub key_changes: usize,
    pub key_changes_near: usize,
    /// Tracks the record doesn't have before this set.
    pub new_tracks: usize,
    /// Among the first sets of the record, where every track looks new.
    pub early: bool,
    /// Tracks also in the set before it. `None` for the first set.
    pub shared_with_previous: Option<usize>,
    pub first_track: PlayedSong,
    pub last_track: PlayedSong,
}

/// A track that used to be a regular. `sets` are those in the query; the
/// rest goes by the whole record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct NotLately {
    pub song: PlayedSong,
    pub sets: usize,
    pub last_date: String,
    pub sets_since: usize,
}

/// How much of what was played has been checked for quality.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayedQuality {
    pub library_tracks: usize,
    pub checked_tracks: usize,
    pub flagged_tracks: usize,
    pub flagged_plays: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct VibeUse {
    /// Library tracks, and those with a play.
    pub library_tracks: usize,
    pub library_played: usize,
    /// In path order.
    pub vibes: Vec<VibePlays>,
}

/// A vibe with the vibes nested in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct VibePlays {
    pub id: VibeId,
    pub name: String,
    pub tracks: usize,
    pub played: usize,
    pub plays: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct Transitions {
    /// Consecutive plays in a set.
    pub changes: usize,
    pub pairs: Vec<PlayedPair>,
    /// Pairs as common as those that a random order of each set would give.
    pub pairs_by_chance: f64,
    pub keys: KeyMoves,
    pub bpm: BpmMoves,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayedPair {
    pub from: PlayedSong,
    pub to: PlayedSong,
    /// Sets where `to` came straight after `from`.
    pub sets: usize,
    /// Sets with both, in any order.
    pub sets_with_both: usize,
}

/// Changes between plays whose keys are both known.
#[derive(Debug, Clone, PartialEq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct KeyMoves {
    pub changes: usize,
    pub same: usize,
    /// One step round the Camelot wheel.
    pub step: usize,
    /// Between the major and minor key of one Camelot number.
    pub relative: usize,
    /// Share that would be one of the three above in a random order.
    pub near_by_chance: Option<f64>,
    /// Counts by key pair, as Camelot wheel ranks (0 is 1A, 23 is 12B).
    pub matrix: Vec<KeyMove>,
}

impl KeyMoves {
    pub fn near(&self) -> usize {
        self.same + self.step + self.relative
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct KeyMove {
    pub from: u8,
    pub to: u8,
    pub changes: usize,
}

/// Changes between plays whose BPMs are both known, with doubles and halves
/// folded together. The pitch fader isn't recorded.
#[derive(Debug, Clone, PartialEq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct BpmMoves {
    pub changes: usize,
    pub faster: usize,
    pub slower: usize,
    pub same: usize,
    /// Within 6%, about what a pitch fader's usual range covers.
    pub within_six: usize,
    pub within_six_by_chance: Option<f64>,
    /// From slower to faster, with a bar for no change in the middle.
    pub bins: Vec<HistoryBin>,
}

/// Tracks that share sets more often than chance would give.
#[derive(Debug, Clone, PartialEq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct Together {
    /// Pairs of tracks that were each in enough sets to test.
    pub tested: usize,
    /// Pairs that would pass by luck alone, on average.
    pub by_luck: f64,
    /// Least likely first.
    pub pairs: Vec<TogetherPair>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct TogetherPair {
    pub a: PlayedSong,
    pub b: PlayedSong,
    pub sets: usize,
    /// Sets they would share by chance, from how many sets each is in and how
    /// long those are.
    pub expected: f64,
}

/// How far plays lean on a few tracks.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct Concentration {
    /// Share of plays from the most played tracks.
    pub curve: Vec<ConcentrationPoint>,
    pub top_tenth: f64,
    pub top_tenth_by_chance: f64,
    /// 0 when every track is played equally often, near 1 when one track
    /// gets every play.
    pub gini: f64,
    pub gini_by_chance: f64,
    /// Equally played tracks that would repeat as often as these do.
    pub effective_tracks: f64,
    pub effective_tracks_by_chance: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ConcentrationPoint {
    /// Share of tracks, most played first.
    pub tracks: f64,
    pub plays: f64,
    /// Plays if every track were equally likely each time.
    pub by_chance: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct Freshness {
    /// Sets after the start of the record.
    pub sets: usize,
    /// Tracks in those sets, once per set, and those the record
    /// doesn't have before.
    pub tracks: usize,
    pub new_tracks: usize,
    /// Tracks first played in a set at least 90 days before the record ends.
    pub followed: usize,
    /// Of those, played in another set within 90 days.
    pub played_again: usize,
}

/// Tracks shared by the latest sets.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct SetSimilarity {
    /// Oldest first.
    pub sets: Vec<i64>,
    pub dates: Vec<String>,
    /// `shared[row][column]` tracks. The diagonal is the set's own size.
    pub shared: Vec<Vec<usize>>,
}

/// One tag's spread over plays, beside its spread over the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayedAndOwned {
    pub field: OwnedField,
    /// Plays of library tracks, and those whose track has the tag.
    pub plays: usize,
    pub plays_with: usize,
    pub owned: usize,
    pub owned_with: usize,
    /// Too few tracks have the tag for the spread to mean much.
    pub sparse: bool,
    pub bins: Vec<PlayedAndOwnedBin>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OwnedField {
    Bpm,
    Key,
    Decade,
    Artist,
    Label,
    Genre,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayedAndOwnedBin {
    pub label: String,
    pub plays: usize,
    pub owned: usize,
}

/// When sets started, in local time.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct SetClock {
    /// From midnight.
    pub hours: Vec<usize>,
    /// From Monday.
    pub weekdays: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistoryBin {
    pub label: String,
    pub count: usize,
}

/// One track's history.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct TrackHistory {
    pub track: PlayedTrack,
    /// Every month of the query, for a strip.
    pub months: Vec<HistoryMonth>,
    /// Newest first.
    pub plays: Vec<TrackPlay>,
    /// What came straight before and after it, in at least two sets.
    pub before: Vec<Neighbor>,
    pub after: Vec<Neighbor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct TrackPlay {
    pub date: String,
    pub time: String,
    /// The set it was in, and its place there from 1.
    pub set: Option<i64>,
    pub place: usize,
    pub of: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct Neighbor {
    pub song: PlayedSong,
    pub sets: usize,
}

/// One set in full.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct SetHistory {
    pub set: PlayedSet,
    pub plays: Vec<SetPlay>,
    /// Sets that share the most tracks with it.
    pub similar: Vec<SimilarSet>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct SetPlay {
    pub song: PlayedSong,
    pub time: String,
    pub deck: i64,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    /// Whether the key is the same as, or next to, the one before. `None`
    /// when either is unknown.
    pub near_key: Option<bool>,
    /// The record doesn't have it before this set.
    pub new: bool,
    /// Seconds until the next load.
    pub gap_seconds: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct SimilarSet {
    pub id: i64,
    pub date: String,
    pub shared: usize,
    pub tracks: usize,
}

/// One entry as Serato recorded it, and what Overtone made of it.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistoryLogRow {
    pub id: i64,
    pub date: String,
    /// `HH:MM:SS`.
    pub time: String,
    pub loaded_at: UnixMillis,
    /// Until the deck was next loaded. Not how long it was heard.
    pub on_deck_seconds: Option<i64>,
    pub deck: i64,
    pub device: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub bpm: Option<f64>,
    /// As Serato stored it.
    pub musical_key: Option<String>,
    pub path: Option<String>,
    pub marked_played: Option<bool>,
    pub not_counted: Option<NotCounted>,
    pub set: Option<i64>,
    pub method: MatchMethod,
    pub track_id: Option<TrackId>,
}

/// Two queries side by side.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct HistoryComparison {
    pub a: ComparedSide,
    pub b: ComparedSide,
    pub shared_tracks: usize,
    /// Most played over both sides first.
    pub shared: Vec<SharedTrack>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ComparedSide {
    pub totals: HistoryTotals,
    pub freshness: Freshness,
    pub key_changes: usize,
    pub key_changes_near: usize,
    pub bpm_median: Option<f64>,
    pub top_tracks: Vec<PlayedTrack>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct SharedTrack {
    pub song: PlayedSong,
    pub plays_a: usize,
    pub plays_b: usize,
}

/// What a statistic means.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Definition {
    pub name: &'static str,
    pub meaning: &'static str,
    /// What it takes before it's shown as more than a count.
    pub minimum: &'static str,
}

/// Every statistic's definition, for the page, the CLI and the docs.
pub const DEFINITIONS: &[Definition] = &[
    Definition {
        name: "Play",
        meaning: "A track Serato marked played that stayed on deck for at least 60 seconds. The same track loaded again within 30 minutes, with no other play in between, is still the same play. Serato records when the deck was next loaded, not when the music stopped, so time on deck isn't time heard.",
        minimum: "None",
    },
    Definition {
        name: "Set",
        meaning: "Plays in one Serato session with no more than 30 minutes between loads.",
        minimum: "5 plays",
    },
    Definition {
        name: "Mixed set",
        meaning: "A set where at least half the changes went to another deck.",
        minimum: "5 plays",
    },
    Definition {
        name: "Time playing",
        meaning: "The time from each play to the next, counting at most 10 minutes for one track. The last play counts its time on deck, up to 4 minutes. An estimate.",
        minimum: "None",
    },
    Definition {
        name: "Pace",
        meaning: "The median time between loads of consecutive plays in a set.",
        minimum: "1 change",
    },
    Definition {
        name: "Not played lately",
        meaning: "Tracks in at least 5 of the sets you're looking at that you haven't played since, in any set or outside one, for at least 15 sets of your whole history.",
        minimum: "5 sets for the track, 15 since",
    },
    Definition {
        name: "New tracks",
        meaning: "Tracks in a set that your history doesn't have before it, over all tracks in the set. You may have played them before Serato's history starts. The first 10 sets of the history are left out of totals, because everything looks new at the start.",
        minimum: "5 sets after the first 10",
    },
    Definition {
        name: "Played again",
        meaning: "Of tracks that first appear in a set at least 90 days before your history ends, those in another set within 90 days.",
        minimum: "30 tracks",
    },
    Definition {
        name: "Shared with the set before",
        meaning: "Tracks also in the previous set, over the tracks in this one.",
        minimum: "2 sets",
    },
    Definition {
        name: "Concentration",
        meaning: "The share of plays that went to the most played tracks. The comparison is what you'd get by picking at random from a crate just big enough that as many tracks get played.",
        minimum: "50 plays",
    },
    Definition {
        name: "Gini",
        meaning: "Twice the area between the concentration curve and an even spread: 0 when all tracks are played equally, near 1 when one track gets every play.",
        minimum: "50 plays",
    },
    Definition {
        name: "Effective tracks",
        meaning: "How many equally played tracks would repeat as often as yours do: plays squared, over the sum of each track's plays squared.",
        minimum: "50 plays",
    },
    Definition {
        name: "Pair you return to",
        meaning: "One track straight after another in at least 3 sets. The comparison is how many pairs would reach 3 sets if every set were played in a random order, worked out exactly.",
        minimum: "3 sets",
    },
    Definition {
        name: "Played together",
        meaning: "Tracks that share more sets than luck explains, at odds under 1 in 1,000. Luck means drawing one track's sets again at random, where longer sets are more likely. Thousands of pairs are tested, so a few can pass by luck: the page says how many.",
        minimum: "3 sets for each track, 3 shared",
    },
    Definition {
        name: "Near key",
        meaning: "The next track is in the same key, one step round the Camelot wheel, or the relative major or minor. The comparison is the same sets in random order.",
        minimum: "30 changes with both keys",
    },
    Definition {
        name: "BPM move",
        meaning: "The difference between two tracks' stored BPMs, with double and half time folded together. Serato doesn't record the pitch fader, so this isn't the tempo you played.",
        minimum: "30 changes with both BPMs",
    },
    Definition {
        name: "Played and owned",
        meaning: "How plays of library tracks spread over a tag, beside how the library spreads over it.",
        minimum: "Half the plays and half the library have the tag",
    },
    Definition {
        name: "Vibe use",
        meaning: "Tracks in a vibe, or a vibe inside it, with at least one play, over all its tracks. Missing files are left out.",
        minimum: "10 tracks",
    },
    Definition {
        name: "Quality flags",
        meaning: "Played library tracks with a Warning or Suspect verdict you haven't reviewed.",
        minimum: "None",
    },
];
