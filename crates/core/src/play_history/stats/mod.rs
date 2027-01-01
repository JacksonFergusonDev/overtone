//! The statistics. Each function takes a [`Scope`], which has every rule and
//! filter applied already.
//!
//! Comparisons with chance are worked out exactly rather than by shuffling,
//! so the same history always gives the same numbers.

mod format;
mod math;
mod metrics;

use std::collections::{BTreeMap, HashMap, HashSet};

use overtone_model::{MusicalKey, QualityVerdict, Track};

use super::matching::{MatchMethod, fold};
use super::plays::{History, HistoryQuery, NotCounted, Play, Run, Scope, date_of, parse_date};
use super::report::{
    ComparedSide, Freshness, HistoryBin, HistoryComparison, HistoryDay, HistoryLogRow,
    HistoryMonth, HistoryRecord, HistorySourceInfo, HistoryTotals, MatchedEntries, Neighbor,
    NotCountedEntries, NotLately, OwnedField, PlayHistoryReport, PlayedAndOwned, PlayedAndOwnedBin,
    PlayedArtist, PlayedPair, PlayedQuality, PlayedSet, PlayedSong, PlayedTrack, SetClock,
    SetHistory, SetPlay, SetSimilarity, SharedTrack, SimilarSet, Together, TogetherPair,
    TrackHistory, TrackPlay, Transitions, VibePlays, VibeUse, minimum,
};
use crate::CoreError;

use format::{flag, month_of, months_between, next_month, owned_value, time_of, times};
use math::{Luck, Split, at_least, count_by, median};
use metrics::{bpm_moves, changes, concentration, key_moves, pace, set_key_changes};

const DAY_MS: i64 = 86_400_000;
const FOLLOW_DAYS: i64 = 90;
/// Sets in the similarity grid, so its cells stay readable.
const GRID_SETS: usize = 40;
/// Rows for tags with many values.
const TOP_VALUES: usize = 15;
/// Past this, months without a play are left out instead of filled in, so one
/// wrong date can't make a chart of centuries.
const MOST_MONTHS: i32 = 50 * 12;
/// How unlikely a pair must be to count as played together.
const TOGETHER_ODDS: f64 = 0.001;

/// An artist's name, plays and number of tracks.
type ArtistPlays<'a> = (String, Vec<(&'a Run, &'a Play)>, usize);

impl History {
    fn song(&self, song: usize) -> PlayedSong {
        let found = &self.songs[song];
        PlayedSong {
            key: self.song_key(song),
            track_id: found.track.map(|at| self.tracks[at].id),
            title: found.title.clone().unwrap_or_else(|| "Untitled".to_owned()),
            artist: found.artist.clone(),
        }
    }

    /// `track:<id>` in the library, else `entry:<id>` of its first entry,
    /// which never changes.
    fn song_key(&self, song: usize) -> String {
        let song = &self.songs[song];
        match song.track {
            Some(at) => format!("track:{}", self.tracks[at].id.0),
            None => format!("entry:{}", song.first_entry),
        }
    }

    /// Where each song was first played, over the whole record.
    fn first_runs(scope: &Scope) -> HashMap<usize, i64> {
        let mut first = HashMap::new();
        for run in &scope.record {
            for play in &run.plays {
                first.entry(play.song).or_insert(run.id);
            }
        }
        first
    }

    fn set_row(
        &self,
        record_sets: &[&Run],
        first_runs: &HashMap<usize, i64>,
        run: &Run,
    ) -> PlayedSet {
        let songs = run.songs();
        let before_count =
            record_sets.partition_point(|r| r.plays[0].loaded_at < run.plays[0].loaded_at);
        let bpms = || run.plays.iter().filter_map(|play| play.bpm);
        let (key_changes, key_changes_near) = set_key_changes(run);
        let local = &run.plays[0].local;
        PlayedSet {
            id: run.id,
            date: run.date(),
            start: format!("{:02}:{:02}", local.hour(), local.minute()),
            device: self.sessions[run.session].device.clone(),
            label: run.label,
            plays: run.plays.len(),
            tracks: songs.len(),
            playing_ms: run.playing_ms,
            pace_seconds: median(pace(run).collect()),
            mixed: run.mixed(),
            bpm_low: bpms().min_by(f64::total_cmp),
            bpm_high: bpms().max_by(f64::total_cmp),
            key_changes,
            key_changes_near,
            new_tracks: songs
                .iter()
                .filter(|song| first_runs.get(song) == Some(&run.id))
                .count(),
            early: before_count < minimum::EARLY_SETS,
            shared_with_previous: before_count
                .checked_sub(1)
                .map(|at| record_sets[at].songs().intersection(&songs).count()),
            first_track: self.song(run.plays[0].song),
            last_track: self.song(run.plays[run.plays.len() - 1].song),
        }
    }

    fn track_row(&self, song: usize, plays: &[(&Run, &Play)]) -> PlayedTrack {
        let track = self.songs[song].track.map(|at| &self.tracks[at]);
        let last = plays[plays.len() - 1].1;
        let busiest = count_by(plays.iter().map(|(_, play)| month_of(play)))
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
            .filter(|_| plays.len() >= minimum::PEAK_PLAYS);
        PlayedTrack {
            song: self.song(song),
            plays: plays.len(),
            sets: sets_in(plays),
            first_date: date_of(&plays[0].1.local),
            last_date: date_of(&last.local),
            busiest_month: busiest.map(|(month, _)| month),
            bpm: track.and_then(|t| t.key_bpm.bpm).or(last.bpm),
            musical_key: track
                .and_then(|t| t.key_bpm.key.as_ref())
                .and_then(|key| key.camelot.clone())
                .or_else(|| last.key.map(MusicalKey::camelot)),
            flagged: track.and_then(flag),
        }
    }

    fn months(scope: &Scope) -> Vec<HistoryMonth> {
        let mut months: BTreeMap<String, HistoryMonth> = BTreeMap::new();
        let blank = |month: &str| HistoryMonth {
            month: month.to_owned(),
            plays: 0,
            sets: 0,
            playing_ms: 0,
        };
        for run in &scope.runs {
            // A run counts on the day it started, as in every filter.
            let month = month_of(&run.plays[0]);
            let entry = months.entry(month.clone()).or_insert_with(|| blank(&month));
            entry.plays += run.plays.len();
            entry.sets += usize::from(run.is_set);
            entry.playing_ms += run.playing_ms;
        }
        let ends = months
            .keys()
            .next()
            .cloned()
            .zip(months.keys().last().cloned());
        if let Some((first, last)) =
            ends.filter(|(first, last)| months_between(first, last) <= MOST_MONTHS)
        {
            let mut month = first;
            while month < last {
                months.entry(month.clone()).or_insert_with(|| blank(&month));
                month = next_month(&month);
            }
        }
        months.into_values().collect()
    }

    fn totals(&self, scope: &Scope) -> HistoryTotals {
        let counts = count_by(scope.plays().map(|play| play.song));
        let method = |play: &Play| self.matches[play.entry].1;
        HistoryTotals {
            plays: scope.plays().count(),
            tracks: counts.len(),
            artists: counts
                .keys()
                .filter_map(|song| self.songs[*song].artist.as_deref())
                .map(fold)
                .collect::<HashSet<_>>()
                .len(),
            sets: scope.sets().count(),
            mixed_sets: scope.sets().filter(|run| run.mixed()).count(),
            plays_in_sets: scope.sets().map(|run| run.plays.len()).sum(),
            playing_ms: scope.runs.iter().map(|run| run.playing_ms).sum(),
            played_once: counts.values().filter(|n| **n == 1).count(),
            matched_plays: scope.plays().filter(|p| method(p).matched()).count(),
            streamed_plays: scope
                .plays()
                .filter(|p| method(p) == MatchMethod::Streaming)
                .count(),
            first_date: scope.runs.first().map(Run::date),
            last_date: scope.runs.last().map(Run::date),
            pace_seconds: median(scope.sets().flat_map(pace).collect()),
        }
    }

    fn record(&self, scope: &Scope) -> HistoryRecord {
        let reasons = count_by(scope.verdicts.iter().filter_map(|v| *v));
        let mut not_counted: Vec<NotCountedEntries> = reasons
            .into_iter()
            .map(|(reason, entries)| NotCountedEntries { reason, entries })
            .collect();
        not_counted.sort_by_key(|row| row.reason);
        let entries = count_by(self.matches.iter().map(|(_, method)| *method));
        let plays = count_by(scope.plays().map(|play| self.matches[play.entry].1));
        let on_deck = self.entries.iter().filter_map(|stored| {
            let entry = &stored.entry;
            let released = entry
                .released_at
                .filter(|_| entry.marked_played != Some(false))?;
            Some((released - entry.loaded_at) as f64 / 1000.0)
        });
        let date =
            |at: usize| date_of(&self.local(self.entries[at].entry.loaded_at, self.session_of[at]));
        HistoryRecord {
            sources: self
                .sources
                .iter()
                .map(|source| HistorySourceInfo {
                    path: source.path.clone(),
                    imported_at: source.imported_at,
                    problem: source.problem.clone(),
                })
                .collect(),
            sessions: self.sessions.len(),
            entries: self.entries.len(),
            first_date: (!self.entries.is_empty()).then(|| date(0)),
            last_date: self.entries.len().checked_sub(1).map(date),
            counted: scope.verdicts.iter().filter(|v| v.is_none()).count(),
            not_counted,
            matching: MatchMethod::ALL
                .into_iter()
                .map(|method| MatchedEntries {
                    method,
                    entries: entries.get(&method).copied().unwrap_or(0),
                    plays: plays.get(&method).copied().unwrap_or(0),
                })
                .collect(),
            on_deck: times(on_deck),
        }
    }

    /// Regulars of the sets in `scope` that the DJ has stopped playing. Only
    /// who was a regular depends on the filter: a track played yesterday
    /// outside it hasn't gone.
    fn not_lately(&self, scope: &Scope) -> Vec<NotLately> {
        let regulars = count_by(scope.sets().flat_map(Run::songs));
        let last: HashMap<usize, &Run> = scope
            .record
            .iter()
            .flat_map(|run| run.plays.iter().map(move |play| (play.song, run)))
            .collect();
        let starts: Vec<i64> = scope
            .record
            .iter()
            .filter(|run| run.is_set)
            .map(|run| run.plays[0].loaded_at)
            .collect();
        let mut out: Vec<NotLately> = regulars
            .into_iter()
            .filter(|(_, sets)| *sets >= minimum::REGULAR_SETS)
            .filter_map(|(song, sets)| {
                let last = last.get(&song)?;
                let played = last.plays[0].loaded_at;
                let sets_since = starts.len() - starts.partition_point(|at| *at <= played);
                (sets_since >= minimum::SETS_SINCE).then(|| NotLately {
                    song: self.song(song),
                    sets,
                    last_date: last.date(),
                    sets_since,
                })
            })
            .collect();
        out.sort_by(|a, b| {
            b.sets
                .cmp(&a.sets)
                .then_with(|| b.last_date.cmp(&a.last_date))
                .then_with(|| a.song.key.cmp(&b.song.key))
        });
        out
    }

    fn pairs(&self, sets: &[&Run]) -> (Vec<PlayedPair>, f64) {
        // Only tracks in at least PAIR_SETS sets can form a qualifying pair.
        let mut song_sets: HashMap<usize, usize> = HashMap::new();
        for run in sets {
            for song in run.songs() {
                *song_sets.entry(song).or_default() += 1;
            }
        }
        let qualifies =
            |song: usize| song_sets.get(&song).copied().unwrap_or(0) >= minimum::PAIR_SETS;

        let mut adjacent: HashMap<(usize, usize), HashSet<i64>> = HashMap::new();
        // Per unordered pair (a < b): the chance of being adjacent in each set
        // with both. The chance is symmetric between (a, b) and (b, a).
        let mut chances: HashMap<(usize, usize), Vec<f64>> = HashMap::new();
        for run in sets {
            for w in run.plays.windows(2) {
                if w[0].song != w[1].song && qualifies(w[0].song) && qualifies(w[1].song) {
                    adjacent
                        .entry((w[0].song, w[1].song))
                        .or_default()
                        .insert(run.id);
                }
            }
            let counts: Vec<(usize, usize)> = count_by(
                run.plays
                    .iter()
                    .map(|play| play.song)
                    .filter(|&song| qualifies(song)),
            )
            .into_iter()
            .collect();
            let plays = run.plays.len() as f64;
            for (i, &(a, times_a)) in counts.iter().enumerate() {
                for &(b, times_b) in &counts[i + 1..] {
                    // Exact for tracks played once, an upper bound beyond.
                    let chance = ((times_a * times_b) as f64 / plays).min(1.0);
                    let key = if a < b { (a, b) } else { (b, a) };
                    chances.entry(key).or_default().push(chance);
                }
            }
        }
        let by_chance = 2.0
            * chances
                .values()
                .filter(|sets| sets.len() >= minimum::PAIR_SETS)
                .map(|sets| at_least(minimum::PAIR_SETS, sets.iter().copied()))
                .sum::<f64>();
        let mut pairs: Vec<PlayedPair> = adjacent
            .into_iter()
            .filter(|(_, sets)| sets.len() >= minimum::PAIR_SETS)
            .map(|((from, to), sets)| {
                let key = if from < to { (from, to) } else { (to, from) };
                PlayedPair {
                    from: self.song(from),
                    to: self.song(to),
                    sets: sets.len(),
                    sets_with_both: chances[&key].len(),
                }
            })
            .collect();
        pairs.sort_by(|a, b| {
            b.sets
                .cmp(&a.sets)
                .then_with(|| a.sets_with_both.cmp(&b.sets_with_both))
                .then_with(|| (&a.from.key, &a.to.key).cmp(&(&b.from.key, &b.to.key)))
        });
        (pairs, by_chance)
    }

    /// Pairs that share more sets than luck would give them. See [`Luck`].
    fn together(&self, sets: &[&Run]) -> Together {
        let set_songs: Vec<HashSet<usize>> = sets.iter().map(|run| run.songs()).collect();
        let mut in_sets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (at, songs) in set_songs.iter().enumerate() {
            for song in songs {
                in_sets.entry(*song).or_default().push(at);
            }
        }
        let sizes: Vec<usize> = set_songs.iter().map(HashSet::len).collect();
        let counts: Vec<usize> = in_sets.values().map(Vec::len).collect();
        let luck = Luck::new(&sizes, &counts);
        let regulars: Vec<(usize, Split, usize)> = in_sets
            .iter()
            .filter(|(_, sets)| sets.len() >= minimum::PAIR_SETS)
            .map(|(song, sets)| (*song, luck.split(sets), sets.len()))
            .collect();
        let regular_idx: HashMap<usize, usize> = regulars
            .iter()
            .enumerate()
            .map(|(idx, (song, _, _))| (*song, idx))
            .collect();
        let mut out = Together::default();
        for (i, (_, split_a, sets_a)) in regulars.iter().enumerate() {
            for (_, split_b, sets_b) in &regulars[i + 1..] {
                out.tested += 1;
                // What luck passes is the odds at the fewest sets that would.
                out.by_luck += Luck::pair_by_luck(
                    (split_a, *sets_a),
                    (split_b, *sets_b),
                    minimum::PAIR_SETS,
                    TOGETHER_ODDS,
                );
            }
        }
        let mut shared: HashMap<(usize, usize), usize> = HashMap::new();
        for songs in &set_songs {
            let mut indices: Vec<usize> = songs
                .iter()
                .filter_map(|song| regular_idx.get(song).copied())
                .collect();
            indices.sort_unstable();
            for (i, &a) in indices.iter().enumerate() {
                for &b in &indices[i + 1..] {
                    *shared.entry((a, b)).or_default() += 1;
                }
            }
        }
        let mut found: Vec<(f64, TogetherPair)> = shared
            .into_iter()
            .filter(|(_, sets)| *sets >= minimum::PAIR_SETS)
            .filter_map(|((ia, ib), sets)| {
                let (a, split_a, sets_a) = &regulars[ia];
                let (b, split_b, sets_b) = &regulars[ib];
                let (odds, expected) =
                    Luck::pair_tail_and_expected((split_a, *sets_a), (split_b, *sets_b), sets);
                (odds < TOGETHER_ODDS).then(|| {
                    let pair = TogetherPair {
                        a: self.song(*a),
                        b: self.song(*b),
                        sets,
                        expected,
                    };
                    (odds, pair)
                })
            })
            .collect();
        found.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| (&a.1.a.key, &a.1.b.key).cmp(&(&b.1.a.key, &b.1.b.key)))
        });
        out.pairs = found.into_iter().map(|(_, pair)| pair).collect();
        out
    }

    fn freshness(&self, scope: &Scope, rows: &[PlayedSet]) -> Freshness {
        let later = || rows.iter().filter(|set| !set.early);
        let mut out = Freshness {
            sets: later().count(),
            tracks: later().map(|set| set.tracks).sum(),
            new_tracks: later().map(|set| set.new_tracks).sum(),
            ..Freshness::default()
        };
        let end = self
            .entries
            .last()
            .map_or(0, |stored| stored.entry.loaded_at);
        let wanted: HashSet<i64> = scope.sets().map(|run| run.id).collect();
        let mut first: HashMap<usize, (i64, bool)> = HashMap::new();
        for run in scope.record.iter().filter(|run| run.is_set) {
            let at = run.plays[0].loaded_at;
            for song in run.songs() {
                match first.get_mut(&song) {
                    None => {
                        if wanted.contains(&run.id) && end - at >= FOLLOW_DAYS * DAY_MS {
                            out.followed += 1;
                            first.insert(song, (at, false));
                        } else {
                            first.insert(song, (at, true));
                        }
                    }
                    Some((since, done)) if !*done => {
                        *done = true;
                        out.played_again += usize::from(at - *since <= FOLLOW_DAYS * DAY_MS);
                    }
                    Some(_) => {}
                }
            }
        }
        out
    }

    fn similarity(sets: &[&Run]) -> SetSimilarity {
        let latest = &sets[sets.len().saturating_sub(GRID_SETS)..];
        let songs: Vec<HashSet<usize>> = latest.iter().map(|run| run.songs()).collect();
        SetSimilarity {
            sets: latest.iter().map(|run| run.id).collect(),
            dates: latest.iter().map(|run| run.date()).collect(),
            shared: songs
                .iter()
                .map(|a| songs.iter().map(|b| a.intersection(b).count()).collect())
                .collect(),
        }
    }

    fn played_and_owned(&self, played: &HashMap<usize, usize>) -> Vec<PlayedAndOwned> {
        let owned: Vec<(&Track, usize)> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| track.missing_since.is_none())
            .map(|(at, track)| (track, played.get(&at).copied().unwrap_or(0)))
            .collect();
        [
            OwnedField::Bpm,
            OwnedField::Key,
            OwnedField::Decade,
            OwnedField::Artist,
            OwnedField::Label,
            OwnedField::Genre,
        ]
        .into_iter()
        .map(|field| {
            // By folded text, keeping the first spelling to show.
            let mut values: HashMap<String, PlayedAndOwnedBin> = HashMap::new();
            for (track, plays) in &owned {
                if let Some(label) = owned_value(field, track) {
                    let bin = values.entry(fold(&label)).or_insert(PlayedAndOwnedBin {
                        label,
                        plays: 0,
                        owned: 0,
                    });
                    bin.plays += plays;
                    bin.owned += 1;
                }
            }
            let mut bins: Vec<PlayedAndOwnedBin> = values.into_values().collect();
            let plays: usize = owned.iter().map(|(_, plays)| plays).sum();
            let plays_with = bins.iter().map(|bin| bin.plays).sum();
            let owned_with = bins.iter().map(|bin| bin.owned).sum();
            let number = |label: &str| {
                label
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<f64>().ok())
                    .unwrap_or(0.0)
            };
            match field {
                OwnedField::Bpm => {
                    bins.sort_by(|a, b| number(&a.label).total_cmp(&number(&b.label)));
                }
                OwnedField::Key => {
                    bins.sort_by_key(|bin| {
                        MusicalKey::parse(&bin.label).map(MusicalKey::wheel_rank)
                    });
                }
                OwnedField::Decade => bins.sort_by(|a, b| a.label.cmp(&b.label)),
                _ => {
                    bins.sort_by(|a, b| {
                        (b.plays, b.owned, &a.label).cmp(&(a.plays, a.owned, &b.label))
                    });
                    bins.truncate(TOP_VALUES);
                }
            }
            let covers = |with: usize, all: usize| with as f64 >= all as f64 * minimum::COVERAGE;
            PlayedAndOwned {
                field,
                plays,
                plays_with,
                owned: owned.len(),
                owned_with,
                sparse: plays == 0
                    || !covers(plays_with, plays)
                    || !covers(owned_with, owned.len()),
                bins,
            }
        })
        .collect()
    }

    fn vibe_use(&self, played: &HashMap<usize, usize>) -> VibeUse {
        let present: Vec<(usize, &Track)> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| track.missing_since.is_none())
            .collect();
        let mut vibes: Vec<VibePlays> = self
            .vibes
            .iter()
            .map(|vibe| {
                let branch: HashSet<_> = self
                    .vibes
                    .iter()
                    .filter(|v| v.id == vibe.id || vibe.path.is_ancestor_of(&v.path))
                    .map(|v| v.id)
                    .collect();
                let plays: Vec<usize> = present
                    .iter()
                    .filter(|(_, track)| track.vibes.iter().any(|v| branch.contains(v)))
                    .map(|(at, _)| played.get(at).copied().unwrap_or(0))
                    .collect();
                VibePlays {
                    id: vibe.id,
                    name: vibe.path.to_string(),
                    tracks: plays.len(),
                    played: plays.iter().filter(|n| **n > 0).count(),
                    plays: plays.iter().sum(),
                }
            })
            .collect();
        vibes.sort_by_key(|vibe| fold(&vibe.name));
        VibeUse {
            library_tracks: present.len(),
            library_played: present
                .iter()
                .filter(|(at, _)| played.contains_key(at))
                .count(),
            vibes,
        }
    }

    fn artists(&self, by_song: &[(usize, Vec<(&Run, &Play)>)]) -> Vec<PlayedArtist> {
        let mut groups: HashMap<String, ArtistPlays<'_>> = HashMap::new();
        for (song, plays) in by_song {
            if let Some(artist) = &self.songs[*song].artist {
                let group = groups
                    .entry(fold(artist))
                    .or_insert_with(|| (artist.clone(), Vec::new(), 0));
                group.1.extend(plays);
                group.2 += 1;
            }
        }
        let mut out: Vec<PlayedArtist> = groups
            .into_values()
            .map(|(artist, mut plays, tracks)| {
                plays.sort_by_key(|(_, play)| play.loaded_at);
                PlayedArtist {
                    artist,
                    plays: plays.len(),
                    tracks,
                    sets: sets_in(&plays),
                    first_date: date_of(&plays[0].1.local),
                    last_date: date_of(&plays[plays.len() - 1].1.local),
                }
            })
            .collect();
        out.sort_by(|a, b| b.plays.cmp(&a.plays).then_with(|| a.artist.cmp(&b.artist)));
        out
    }

    /// Everything the page shows for `query`.
    pub fn report(&self, query: &HistoryQuery) -> Result<PlayHistoryReport, CoreError> {
        let scope = self.scope(query)?;
        let sets: Vec<&Run> = scope.sets().collect();
        let record_sets: Vec<&Run> = scope.record.iter().filter(|r| r.is_set).collect();
        let first_runs = Self::first_runs(&scope);
        let by_song = by_song(&scope);
        let mut tracks: Vec<PlayedTrack> = by_song
            .iter()
            .map(|(song, plays)| self.track_row(*song, plays))
            .collect();
        tracks.sort_by(|a, b| {
            b.plays
                .cmp(&a.plays)
                .then_with(|| b.sets.cmp(&a.sets))
                .then_with(|| b.last_date.cmp(&a.last_date))
                .then_with(|| a.song.key.cmp(&b.song.key))
        });
        // Plays by index into the library's tracks.
        let played: HashMap<usize, usize> = by_song
            .iter()
            .filter_map(|(song, plays)| Some((self.songs[*song].track?, plays.len())))
            .collect();
        let mut set_rows: Vec<PlayedSet> = sets
            .iter()
            .map(|run| self.set_row(&record_sets, &first_runs, run))
            .collect();
        let freshness = self.freshness(&scope, &set_rows);
        set_rows.reverse();
        let mut ignored_sets: Vec<PlayedSet> = scope
            .ignored_sets
            .iter()
            .map(|run| self.set_row(&record_sets, &first_runs, run))
            .collect();
        ignored_sets.reverse();
        let (pairs, pairs_by_chance) = self.pairs(&sets);
        let mut days: Vec<HistoryDay> = count_by(
            scope
                .runs
                .iter()
                .flat_map(|run| std::iter::repeat_n(run.date(), run.plays.len())),
        )
        .into_iter()
        .map(|(date, plays)| HistoryDay { date, plays })
        .collect();
        days.sort_by(|a, b| a.date.cmp(&b.date));
        let mut clock_counts = SetClock {
            hours: vec![0; 24],
            weekdays: vec![0; 7],
        };
        for run in &sets {
            let local = &run.plays[0].local;
            clock_counts.hours[usize::from(local.hour().unsigned_abs())] += 1;
            let weekday = local.weekday().to_monday_zero_offset();
            clock_counts.weekdays[usize::from(weekday.unsigned_abs())] += 1;
        }
        let mut decks: Vec<(i64, usize)> = count_by(scope.plays().map(|play| play.deck))
            .into_iter()
            .collect();
        decks.sort_unstable();
        let flagged: Vec<&PlayedTrack> = tracks.iter().filter(|t| t.flagged.is_some()).collect();
        Ok(PlayHistoryReport {
            query: query.clone(),
            record: self.record(&scope),
            totals: self.totals(&scope),
            months: Self::months(&scope),
            days,
            quality: PlayedQuality {
                library_tracks: played.len(),
                checked_tracks: played
                    .keys()
                    .filter(|at| {
                        self.tracks[**at]
                            .quality
                            .as_ref()
                            .is_some_and(|q| q.verdict != QualityVerdict::Unchecked)
                    })
                    .count(),
                flagged_tracks: flagged.len(),
                flagged_plays: flagged.iter().map(|t| t.plays).sum(),
            },
            artists: self.artists(&by_song),
            sets: set_rows,
            ignored_sets,
            not_lately: self.not_lately(&scope),
            never_played: self
                .tracks
                .iter()
                .enumerate()
                .filter(|(at, track)| track.missing_since.is_none() && !played.contains_key(at))
                .map(|(_, track)| track.id)
                .collect(),
            vibes: self.vibe_use(&played),
            transitions: Transitions {
                changes: changes(&sets).count(),
                pairs,
                pairs_by_chance,
                keys: key_moves(&sets),
                bpm: bpm_moves(&sets),
            },
            together: self.together(&sets),
            concentration: concentration(&tracks.iter().map(|t| t.plays).collect::<Vec<_>>()),
            freshness,
            similarity: Self::similarity(&sets),
            owned: self.played_and_owned(&played),
            clock: clock_counts,
            decks: decks
                .into_iter()
                .map(|(deck, count)| HistoryBin {
                    label: if deck > 0 {
                        format!("Deck {deck}")
                    } else {
                        "Unknown".to_owned()
                    },
                    count,
                })
                .collect(),
            pace: times(sets.iter().flat_map(|run| pace(run))),
            tracks,
        })
    }

    /// One track's history, or `None` when it has no play in the query.
    pub fn track(
        &self,
        query: &HistoryQuery,
        key: &str,
    ) -> Result<Option<TrackHistory>, CoreError> {
        let scope = self.scope(query)?;
        let Some((song, plays)) = by_song(&scope)
            .into_iter()
            .find(|(song, _)| self.song_key(*song) == key)
        else {
            return Ok(None);
        };
        let mut months: Vec<HistoryMonth> = Self::months(&scope);
        for month in &mut months {
            (month.plays, month.sets, month.playing_ms) = (0, 0, 0);
        }
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for run in scope.sets() {
            let (mut here_before, mut here_after) = (HashSet::new(), HashSet::new());
            for w in run.plays.windows(2) {
                if w[1].song == song {
                    here_before.insert(w[0].song);
                }
                if w[0].song == song {
                    here_after.insert(w[1].song);
                }
            }
            before.extend(here_before);
            after.extend(here_after);
        }
        let neighbors = |songs: Vec<usize>| {
            let mut out: Vec<Neighbor> = count_by(songs)
                .into_iter()
                .filter(|(_, sets)| *sets >= 2)
                .map(|(song, sets)| Neighbor {
                    song: self.song(song),
                    sets,
                })
                .collect();
            out.sort_by(|a, b| {
                b.sets
                    .cmp(&a.sets)
                    .then_with(|| a.song.key.cmp(&b.song.key))
            });
            out
        };
        for run in &scope.runs {
            let count = run.plays.iter().filter(|play| play.song == song).count();
            if count > 0
                && let Some(month) = months
                    .iter_mut()
                    .find(|m| m.month == month_of(&run.plays[0]))
            {
                month.plays += count;
                month.sets += usize::from(run.is_set);
            }
        }
        Ok(Some(TrackHistory {
            track: self.track_row(song, &plays),
            months,
            plays: plays
                .iter()
                .rev()
                .map(|(run, play)| TrackPlay {
                    date: date_of(&play.local),
                    time: time_of(play),
                    set: run.is_set.then_some(run.id),
                    place: run
                        .plays
                        .iter()
                        .position(|p| p.entry == play.entry)
                        .map_or(0, |at| at + 1),
                    of: run.plays.len(),
                })
                .collect(),
            before: neighbors(before),
            after: neighbors(after),
        }))
    }

    /// One set, ignored or not. `None` when these rules give no such set.
    pub fn set(&self, query: &HistoryQuery, id: i64) -> Result<Option<SetHistory>, CoreError> {
        let scope = self.scope(&HistoryQuery {
            set: Some(id),
            ..query.clone()
        })?;
        let Some(run) = scope.sets().next() else {
            return Ok(None);
        };
        let first_runs = Self::first_runs(&scope);
        let songs = run.songs();
        let mut similar: Vec<SimilarSet> = scope
            .record
            .iter()
            .filter(|other| other.is_set && other.id != id)
            .map(|other| {
                let theirs = other.songs();
                SimilarSet {
                    id: other.id,
                    date: other.date(),
                    shared: theirs.intersection(&songs).count(),
                    tracks: theirs.len(),
                }
            })
            .filter(|other| other.shared >= 2)
            .collect();
        similar.sort_by(|a, b| b.shared.cmp(&a.shared).then_with(|| b.date.cmp(&a.date)));
        similar.truncate(5);
        let record_sets: Vec<&Run> = scope.record.iter().filter(|r| r.is_set).collect();
        Ok(Some(SetHistory {
            set: self.set_row(&record_sets, &first_runs, run),
            plays: run
                .plays
                .iter()
                .enumerate()
                .map(|(at, play)| {
                    let previous = at.checked_sub(1).map(|at| &run.plays[at]);
                    SetPlay {
                        song: self.song(play.song),
                        time: time_of(play),
                        deck: play.deck,
                        bpm: play.bpm,
                        musical_key: play.key.map(MusicalKey::camelot),
                        near_key: previous
                            .and_then(|p| p.key)
                            .zip(play.key)
                            .map(|(a, b)| a.is_camelot_adjacent(b)),
                        new: first_runs.get(&play.song) == Some(&run.id),
                        gap_seconds: run
                            .plays
                            .get(at + 1)
                            .map(|next| (next.loaded_at - play.loaded_at) / 1000),
                    }
                })
                .collect(),
            similar,
        }))
    }

    /// Every entry in the query's dates, newest first. With a filter on sets,
    /// only entries that count in one of them.
    pub fn log(&self, query: &HistoryQuery) -> Result<Vec<HistoryLogRow>, CoreError> {
        let scope = self.scope(query)?;
        let counted: HashSet<usize> = scope.plays().map(|play| play.entry).collect();
        let (from, to) = (
            parse_date(query.from.as_deref())?,
            parse_date(query.to.as_deref())?,
        );
        let sets_only = query.sets != super::SetFilter::All || query.set.is_some();
        let mut out = Vec::new();
        for (at, stored) in self.entries.iter().enumerate().rev() {
            let entry = &stored.entry;
            let local = self.local(entry.loaded_at, self.session_of[at]);
            let date = local.date();
            let verdict = scope.verdicts[at];
            // A play goes where its set goes, which may have started the day
            // before. Anything else goes by its own date.
            let shown = if verdict.is_none() {
                counted.contains(&at)
            } else {
                !sets_only && from.is_none_or(|from| date >= from) && to.is_none_or(|to| date <= to)
            };
            if !shown {
                continue;
            }
            let (song, method) = self.matches[at];
            out.push(HistoryLogRow {
                id: stored.id,
                date: date.to_string(),
                time: local.time().strftime("%H:%M:%S").to_string(),
                loaded_at: entry.loaded_at,
                on_deck_seconds: entry
                    .released_at
                    .map(|released| (released - entry.loaded_at) / 1000),
                deck: entry.deck,
                device: self.sessions[self.session_of[at]].device.clone(),
                title: entry.title.clone(),
                artist: entry.artist.clone(),
                album: entry.album.clone(),
                genre: entry.genre.clone(),
                bpm: entry.bpm,
                musical_key: entry.key.clone(),
                path: entry.path.clone().or_else(|| entry.stream_uri.clone()),
                marked_played: entry.marked_played,
                not_counted: verdict,
                set: scope
                    .set_of
                    .get(&at)
                    .copied()
                    .filter(|_| verdict != Some(NotCounted::Ignored)),
                method,
                track_id: self.songs[song].track.map(|t| self.tracks[t].id),
            });
        }
        Ok(out)
    }

    /// Two queries side by side.
    pub fn compare(
        &self,
        a: &HistoryQuery,
        b: &HistoryQuery,
    ) -> Result<HistoryComparison, CoreError> {
        let side = |query: &HistoryQuery| -> Result<_, CoreError> {
            let scope = self.scope(query)?;
            let record_sets: Vec<&Run> = scope.record.iter().filter(|r| r.is_set).collect();
            let first_runs = Self::first_runs(&scope);
            let rows: Vec<PlayedSet> = scope
                .sets()
                .map(|run| self.set_row(&record_sets, &first_runs, run))
                .collect();
            let mut tracks: Vec<PlayedTrack> = by_song(&scope)
                .iter()
                .map(|(song, plays)| self.track_row(*song, plays))
                .collect();
            tracks.sort_by(|a, b| {
                (b.plays, b.sets, &a.song.key).cmp(&(a.plays, a.sets, &b.song.key))
            });
            let plays: HashMap<String, (PlayedSong, usize)> = tracks
                .iter()
                .map(|t| (t.song.key.clone(), (t.song.clone(), t.plays)))
                .collect();
            tracks.truncate(5);
            let side = ComparedSide {
                totals: self.totals(&scope),
                freshness: self.freshness(&scope, &rows),
                key_changes: rows.iter().map(|set| set.key_changes).sum(),
                key_changes_near: rows.iter().map(|set| set.key_changes_near).sum(),
                bpm_median: median(scope.plays().filter_map(|play| play.bpm).collect()),
                top_tracks: tracks,
            };
            Ok((side, plays))
        };
        let ((a, plays_a), (b, plays_b)) = (side(a)?, side(b)?);
        let mut shared: Vec<SharedTrack> = plays_a
            .into_iter()
            .filter_map(|(key, (song, plays_a))| {
                let (_, plays_b) = plays_b.get(&key)?;
                Some(SharedTrack {
                    song,
                    plays_a,
                    plays_b: *plays_b,
                })
            })
            .collect();
        shared.sort_by(|a, b| {
            (b.plays_a + b.plays_b, &a.song.key).cmp(&(a.plays_a + a.plays_b, &b.song.key))
        });
        let shared_tracks = shared.len();
        shared.truncate(20);
        Ok(HistoryComparison {
            a,
            b,
            shared_tracks,
            shared,
        })
    }
}

/// Plays by song, each in order.
fn by_song(scope: &Scope) -> Vec<(usize, Vec<(&Run, &Play)>)> {
    let mut groups: BTreeMap<usize, Vec<(&Run, &Play)>> = BTreeMap::new();
    for run in &scope.runs {
        for play in &run.plays {
            groups.entry(play.song).or_default().push((run, play));
        }
    }
    groups.into_iter().collect()
}

fn sets_in(plays: &[(&Run, &Play)]) -> usize {
    plays
        .iter()
        .filter(|(run, _)| run.is_set)
        .map(|(run, _)| run.id)
        .collect::<HashSet<_>>()
        .len()
}
