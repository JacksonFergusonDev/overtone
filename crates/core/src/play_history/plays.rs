//! From what the DJ app recorded to plays and sets.
//!
//! Every rule and filter is applied here and nowhere else. A statistic takes
//! a [`Scope`], so the page, the CLI and the exports can't count differently.

use std::collections::{HashMap, HashSet};

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::{Offset, TimeZone};
use overtone_library::{
    HistoryDecisions, HistorySource, Library, SetLabel, StoredEntry, StoredSession,
};
use overtone_model::{DjApp, Track, UnixMillis, Vibe};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::matching::{MatchMethod, Matcher, fold};
use crate::CoreError;

/// A track loaded again this soon, with no other play between, is one play.
const REPEAT_WITHIN_MS: i64 = 30 * 60_000;
/// Time playing counts at most this much for one track.
const LONGEST_GAP_MS: i64 = 10 * 60_000;
/// The last track of a set has no next one, so its time on deck counts, up
/// to this.
const LONGEST_LAST_MS: i64 = 4 * 60_000;

/// The adjustable rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(default)]
pub struct PlayRules {
    /// Shortest time on deck that counts as a play.
    pub min_seconds: u32,
    /// Longest gap between two loads in one set.
    pub max_gap_minutes: u32,
    /// Fewest plays that make a set.
    pub min_set_plays: u32,
}

impl Default for PlayRules {
    fn default() -> Self {
        Self {
            min_seconds: 60,
            max_gap_minutes: 30,
            min_set_plays: 5,
        }
    }
}

/// Which sets to count. Anything but `All` leaves out plays outside sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SetFilter {
    #[default]
    All,
    /// Labeled a gig.
    Gig,
    /// Labeled practice.
    Practice,
    /// At least half the changes went to another deck.
    Mixed,
}

/// What to report on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(default)]
pub struct HistoryQuery {
    pub rules: PlayRules,
    pub sets: SetFilter,
    /// First local date to count, `YYYY-MM-DD`.
    pub from: Option<String>,
    /// Last local date to count, `YYYY-MM-DD`.
    pub to: Option<String>,
    /// Only this set, whatever its date or label.
    pub set: Option<i64>,
}

/// Why an entry isn't a play.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum NotCounted {
    /// Serato didn't mark it played.
    NotMarked,
    /// Serato recorded no release.
    NoRelease,
    /// On deck for less than the shortest play.
    TooShort,
    /// The same track again within 30 minutes, with no other play between.
    Repeat,
    /// In a set labeled ignored.
    Ignored,
}

/// The music an entry was, whether or not the library has it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Song {
    /// Index into the library's tracks.
    pub track: Option<usize>,
    /// The id of the first entry with it.
    pub first_entry: i64,
    pub title: Option<String>,
    pub artist: Option<String>,
}

/// An entry that counts.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Play {
    /// Index into the entries.
    pub entry: usize,
    pub song: usize,
    pub loaded_at: UnixMillis,
    pub deck: i64,
    pub local: DateTime,
    pub bpm: Option<f64>,
    pub key: Option<overtone_model::MusicalKey>,
}

/// Plays with no long gap between them, in one session.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Run {
    /// The first play's entry id.
    pub id: i64,
    pub session: usize,
    pub plays: Vec<Play>,
    pub label: Option<SetLabel>,
    /// Long enough to be a set.
    pub is_set: bool,
    pub playing_ms: i64,
}

impl Run {
    /// Changes to another deck, over changes where both decks are known.
    pub fn deck_changes(&self) -> (usize, usize) {
        let known = || {
            self.plays
                .windows(2)
                .filter(|w| w[0].deck > 0 && w[1].deck > 0)
        };
        (
            known().filter(|w| w[0].deck != w[1].deck).count(),
            known().count(),
        )
    }

    pub fn mixed(&self) -> bool {
        let (switched, known) = self.deck_changes();
        known > 0 && switched * 2 >= known
    }

    pub fn date(&self) -> String {
        date_of(&self.plays[0].local)
    }

    pub fn songs(&self) -> HashSet<usize> {
        self.plays.iter().map(|play| play.song).collect()
    }
}

pub(super) fn date_of(local: &DateTime) -> String {
    local.date().to_string()
}

/// Everything read from the library, matched to its tracks.
pub struct History {
    pub(super) sources: Vec<HistorySource>,
    pub(super) sessions: Vec<StoredSession>,
    pub(super) entries: Vec<StoredEntry>,
    pub(super) labels: HashMap<i64, SetLabel>,
    pub(super) decisions: HistoryDecisions,
    pub(super) tracks: Vec<Track>,
    pub(super) vibes: Vec<Vibe>,
    pub(super) songs: Vec<Song>,
    /// Per entry: its song and how it was matched.
    pub(super) matches: Vec<(usize, MatchMethod)>,
    /// Per entry: its session.
    pub(super) session_of: Vec<usize>,
    zone: TimeZone,
}

/// The runs a query covers, and all of them for statistics that look back
/// past its start.
pub(super) struct Scope {
    pub runs: Vec<Run>,
    /// Every run not ignored, whatever the filter.
    pub record: Vec<Run>,
    /// Every set labeled ignored under the query's rules.
    pub ignored_sets: Vec<Run>,
    /// Per entry, over the whole history.
    pub verdicts: Vec<Option<NotCounted>>,
    /// Per entry: the set that holds it.
    pub set_of: HashMap<usize, i64>,
}

impl Scope {
    pub fn plays(&self) -> impl Iterator<Item = &Play> {
        self.runs.iter().flat_map(|run| &run.plays)
    }

    pub fn sets(&self) -> impl Iterator<Item = &Run> {
        self.runs.iter().filter(|run| run.is_set)
    }
}

impl History {
    /// Reads the history and matches it to the library's tracks. `zone` dates
    /// sessions that don't record an offset of their own.
    pub fn load(library: &Library, zone: TimeZone) -> Result<Self, CoreError> {
        let sources = library.play_history_sources(DjApp::Serato)?;
        let sessions = library.play_history_sessions()?;
        let entries = library.play_history_entries()?;
        let labels = library.play_history_labels()?;
        let tracks = library.tracks()?;
        let vibes = library.vibes()?;

        let decisions = library.play_history_decisions()?;
        let matcher = Matcher::new(&tracks);
        #[derive(Hash, PartialEq, Eq)]
        enum SongIdentity {
            Track(usize),
            Stream(String),
            File(String, String),
        }
        let mut songs: Vec<Song> = Vec::new();
        let mut known: HashMap<SongIdentity, usize> = HashMap::new();
        let mut matches = Vec::with_capacity(entries.len());
        for stored in &entries {
            let StoredEntry { id, entry, .. } = stored;
            let candidates = matcher.candidates(entry);
            let entry_decisions = if decisions.is_empty() {
                None
            } else {
                decisions.get(&stored.decision_key())
            };
            let (track, method) = matcher.find(stored, entry_decisions, &candidates);
            let title = entry.title.as_deref().or(entry.file_name.as_deref());
            // An unmatched song is its stream, or its file name and title.
            let identity = match (track, &entry.stream_uri) {
                (Some(at), _) => SongIdentity::Track(at),
                (None, Some(uri)) => SongIdentity::Stream(uri.clone()),
                (None, None) => SongIdentity::File(
                    fold(entry.file_name.as_deref().unwrap_or_default()),
                    fold(title.unwrap_or_default()),
                ),
            };
            let song = *known.entry(identity).or_insert_with(|| {
                let tags = track.map(|at| &tracks[at].tags);
                songs.push(Song {
                    track,
                    first_entry: *id,
                    title: tags
                        .and_then(|tags| tags.title.as_deref())
                        .or(title)
                        .map(str::to_owned),
                    artist: tags
                        .and_then(|tags| tags.artist.as_deref())
                        .or(entry.artist.as_deref())
                        .map(str::to_owned),
                });
                songs.len() - 1
            });
            matches.push((song, method));
        }
        drop(matcher);

        let index: HashMap<i64, usize> = sessions
            .iter()
            .enumerate()
            .map(|(at, session)| (session.id, at))
            .collect();
        let session_of = entries.iter().map(|e| index[&e.session_id]).collect();
        Ok(Self {
            sources,
            sessions,
            entries,
            labels,
            decisions,
            tracks,
            vibes,
            songs,
            matches,
            session_of,
            zone,
        })
    }

    /// Wall-clock time where the session was played.
    pub(super) fn local(&self, at: UnixMillis, session: usize) -> DateTime {
        let time = Timestamp::from_millisecond(at).unwrap_or(Timestamp::UNIX_EPOCH);
        let offset = self.sessions[session]
            .utc_offset
            .and_then(|seconds| Offset::from_seconds(seconds).ok())
            .unwrap_or_else(|| self.zone.to_offset(time));
        offset.to_datetime(time)
    }

    /// Every run under `rules`, ignored ones included, and why each entry
    /// that isn't in one doesn't count.
    fn runs(&self, rules: PlayRules) -> (Vec<Run>, Vec<Option<NotCounted>>) {
        let mut verdicts = vec![None; self.entries.len()];
        let mut by_session: Vec<Vec<usize>> = vec![Vec::new(); self.sessions.len()];
        for (at, session) in self.session_of.iter().enumerate() {
            by_session[*session].push(at);
        }
        let min_ms = i64::from(rules.min_seconds) * 1000;
        let max_gap = i64::from(rules.max_gap_minutes) * 60_000;
        let mut runs: Vec<Run> = Vec::new();
        for (session, entries) in by_session.iter().enumerate() {
            let mut last: Option<(usize, UnixMillis, bool)> = None;
            let mut open = false;
            for &at in entries {
                let entry = &self.entries[at].entry;
                let song = self.matches[at].0;
                let label = self.labels.get(&self.entries[at].id).copied();
                let ignored = label == Some(SetLabel::Ignored);
                let verdict = if entry.marked_played == Some(false) {
                    Some(NotCounted::NotMarked)
                } else if let Some(released_at) = entry.released_at {
                    if released_at - entry.loaded_at < min_ms {
                        Some(NotCounted::TooShort)
                    } else if last.is_some_and(|(previous, when, was_ignored)| {
                        // An ignored play can't take the place of one that counts.
                        previous == song
                            && was_ignored == ignored
                            && entry.loaded_at - when <= REPEAT_WITHIN_MS
                    }) {
                        Some(NotCounted::Repeat)
                    } else {
                        None
                    }
                } else {
                    Some(NotCounted::NoRelease)
                };
                verdicts[at] = verdict;
                if verdict.is_some() {
                    continue;
                }
                let gap = last.map(|(_, when, _)| entry.loaded_at - when);
                last = Some((song, entry.loaded_at, ignored));
                let track = self.songs[song].track.map(|t| &self.tracks[t]);
                let play = Play {
                    entry: at,
                    song,
                    loaded_at: entry.loaded_at,
                    deck: entry.deck,
                    local: self.local(entry.loaded_at, session),
                    // What the DJ saw then, and the library's when it's blank.
                    bpm: entry.bpm.or_else(|| track.and_then(|t| t.key_bpm.bpm)),
                    key: entry
                        .key
                        .as_deref()
                        .and_then(overtone_model::MusicalKey::parse)
                        .or_else(|| {
                            track
                                .and_then(|t| t.key_bpm.key.as_ref())
                                .and_then(|k| overtone_model::MusicalKey::parse(&k.raw))
                        }),
                };
                match runs.last_mut() {
                    Some(run)
                        if open
                            && gap.is_some_and(|gap| gap <= max_gap)
                            && labels_meet(run.label, label) =>
                    {
                        run.plays.push(play);
                        run.label = run.label.or(label);
                    }
                    _ => runs.push(Run {
                        id: self.entries[at].id,
                        session,
                        plays: vec![play],
                        label,
                        is_set: false,
                        playing_ms: 0,
                    }),
                }
                open = true;
            }
        }
        for run in &mut runs {
            run.is_set = run.plays.len() >= rules.min_set_plays.max(2) as usize;
            run.playing_ms = self.playing_ms(run);
        }
        runs.sort_by_key(|run| run.plays[0].loaded_at);
        (runs, verdicts)
    }

    /// The entries that a label on the set `id` goes on: every entry from its
    /// first play to its last, counted or not, and those around it that don't
    /// count and are no further away than the longest gap. Whatever other
    /// rules make of that night, its plays then carry the label.
    pub(super) fn entries_of_set(&self, rules: PlayRules, id: i64) -> Option<Vec<i64>> {
        let (runs, _) = self.runs(rules);
        let run = runs.iter().find(|run| run.is_set && run.id == id)?;
        let played: HashSet<usize> = runs
            .iter()
            .flat_map(|run| run.plays.iter().map(|play| play.entry))
            .collect();
        let session: Vec<usize> = (0..self.entries.len())
            .filter(|at| self.session_of[*at] == run.session)
            .collect();
        let place = |play: &Play| session.iter().position(|at| *at == play.entry);
        let first = place(run.plays.first()?)?;
        let last = place(run.plays.last()?)?;
        let max_gap = i64::from(rules.max_gap_minutes) * 60_000;
        let near = |at: usize, end: usize| {
            let time = |at: usize| self.entries[session[at]].entry.loaded_at;
            !played.contains(&session[at]) && (time(at) - time(end)).abs() <= max_gap
        };
        let before = (0..first).rev().take_while(|at| near(*at, first)).count();
        let after = (last + 1..session.len())
            .take_while(|at| near(*at, last))
            .count();
        Some(
            session[first - before..=last + after]
                .iter()
                .map(|at| self.entries[*at].id)
                .collect(),
        )
    }

    fn playing_ms(&self, run: &Run) -> i64 {
        let gaps: i64 = run
            .plays
            .windows(2)
            .map(|w| (w[1].loaded_at - w[0].loaded_at).clamp(0, LONGEST_GAP_MS))
            .sum();
        let last = run.plays.last().map_or(0, |play| {
            let entry = &self.entries[play.entry].entry;
            entry
                .released_at
                .map_or(0, |released| released - entry.loaded_at)
                .clamp(0, LONGEST_LAST_MS)
        });
        gaps + last
    }

    /// Applies a query's rules and filters.
    pub(super) fn scope(&self, query: &HistoryQuery) -> Result<Scope, CoreError> {
        let from = parse_date(query.from.as_deref())?;
        let to = parse_date(query.to.as_deref())?;
        let (runs, mut verdicts) = self.runs(query.rules);
        let mut set_of = HashMap::new();
        for run in &runs {
            for play in &run.plays {
                if run.label == Some(SetLabel::Ignored) {
                    verdicts[play.entry] = Some(NotCounted::Ignored);
                }
                if run.is_set {
                    set_of.insert(play.entry, run.id);
                }
            }
        }
        let record: Vec<Run> = runs
            .iter()
            .filter(|run| run.label != Some(SetLabel::Ignored))
            .cloned()
            .collect();
        let ignored_sets: Vec<Run> = runs
            .iter()
            .filter(|run| run.is_set && run.label == Some(SetLabel::Ignored))
            .cloned()
            .collect();
        let covered = |run: &Run| {
            if let Some(set) = query.set {
                return run.id == set;
            }
            // A run belongs to the day it started, so a night that passes
            // midnight stays whole.
            let date = run.plays[0].local.date();
            run.label != Some(SetLabel::Ignored)
                && from.is_none_or(|from| date >= from)
                && to.is_none_or(|to| date <= to)
                && match query.sets {
                    SetFilter::All => true,
                    SetFilter::Gig => run.is_set && run.label == Some(SetLabel::Gig),
                    SetFilter::Practice => run.is_set && run.label == Some(SetLabel::Practice),
                    SetFilter::Mixed => run.is_set && run.mixed(),
                }
        };
        Ok(Scope {
            runs: runs.into_iter().filter(covered).collect(),
            record,
            ignored_sets,
            verdicts,
            set_of,
        })
    }
}

/// Whether a play with one label can join a run with another. Two labels
/// never share a run, so each keeps its plays. A gig or practice set takes in
/// plays without a label, such as those played after it was labeled. An
/// ignored one doesn't: only what was ignored stays out of the statistics.
fn labels_meet(run: Option<SetLabel>, play: Option<SetLabel>) -> bool {
    run == play
        || match (run, play) {
            (None, Some(label)) | (Some(label), None) => label != SetLabel::Ignored,
            _ => false,
        }
}

pub(super) fn parse_date(text: Option<&str>) -> Result<Option<jiff::civil::Date>, CoreError> {
    text.map(|text| {
        text.parse()
            .map_err(|_| CoreError::PlayHistory(format!("\"{text}\" isn't a date like 2025-12-31")))
    })
    .transpose()
}
