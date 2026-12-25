//! The statistics. Each function takes a [`Scope`], which has every rule and
//! filter applied already.
//!
//! Comparisons with chance are worked out exactly rather than by shuffling,
//! so the same history always gives the same numbers.

use std::collections::{BTreeMap, HashMap, HashSet};

use overtone_library::Library;
use overtone_model::{MusicalKey, QualityVerdict, ReviewStatus, Track};

use super::matching::{MatchMethod, bpm_step, fold};
use super::plays::{History, HistoryQuery, NotCounted, Play, Run, Scope, date_of};
use super::report::{
    BpmMoves, ComparedSide, Concentration, ConcentrationPoint, Freshness, HistoryBin,
    HistoryComparison, HistoryDay, HistoryLogRow, HistoryMonth, HistoryRecord, HistorySourceInfo,
    HistoryTotals, KeyMove, KeyMoves, MatchedEntries, Neighbor, NotCountedEntries, NotLately,
    OwnedField, PlayHistoryReport, PlayedAndOwned, PlayedAndOwnedBin, PlayedArtist, PlayedPair,
    PlayedQuality, PlayedSet, PlayedSong, PlayedTrack, SetClock, SetHistory, SetPlay,
    SetSimilarity, SharedTrack, SimilarSet, Together, TogetherPair, TrackHistory, TrackPlay,
    Transitions, VibePlays, VibeUse, minimum,
};
use crate::CoreError;

const DAY_MS: i64 = 86_400_000;
const FOLLOW_DAYS: i64 = 90;
/// Sets in the similarity grid, so its cells stay readable.
const GRID_SETS: usize = 40;
/// Rows for tags with many values.
const TOP_VALUES: usize = 15;
/// How unlikely a pair must be to count as played together.
const TOGETHER_ODDS: f64 = 0.001;

fn count_by<K: std::hash::Hash + Eq>(items: impl IntoIterator<Item = K>) -> HashMap<K, usize> {
    let mut counts = HashMap::new();
    for item in items {
        *counts.entry(item).or_default() += 1;
    }
    counts
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len() % 2 == 1 {
        values[middle]
    } else {
        f64::midpoint(*values.get(middle.checked_sub(1)?)?, values[middle])
    })
}

/// Bins of `edges`, with one below the first and one from the last up.
fn bins(edges: &[f64], labels: Vec<String>, values: impl Iterator<Item = f64>) -> Vec<HistoryBin> {
    let mut counts = vec![0; edges.len() + 1];
    for value in values {
        counts[edges.partition_point(|edge| *edge <= value)] += 1;
    }
    labels
        .into_iter()
        .zip(counts)
        .map(|(label, count)| HistoryBin { label, count })
        .collect()
}

/// Labels for `edges`: `under a`, `a to b`, `b or more`.
fn labels(edges: &[f64], show: impl Fn(f64) -> String) -> Vec<String> {
    let mut out = vec![format!("under {}", show(edges[0]))];
    out.extend(
        edges
            .windows(2)
            .map(|w| format!("{} to {}", show(w[0]), show(w[1]))),
    );
    out.push(format!("{} or more", show(edges[edges.len() - 1])));
    out
}

fn clock(seconds: f64) -> String {
    let seconds = seconds.round();
    if seconds < 60.0 {
        format!("{seconds} s")
    } else if seconds >= 3600.0 {
        format!("{} h", seconds / 3600.0)
    } else if seconds % 60.0 == 0.0 {
        format!("{} min", seconds / 60.0)
    } else {
        format!("{}:{:02} min", (seconds / 60.0).floor(), seconds % 60.0)
    }
}

fn pace(run: &Run) -> impl Iterator<Item = f64> {
    run.plays
        .windows(2)
        .map(|w| (w[1].loaded_at - w[0].loaded_at) as f64 / 1000.0)
}

fn changes<'a>(sets: &'a [&'a Run]) -> impl Iterator<Item = (&'a Play, &'a Play)> {
    sets.iter()
        .flat_map(|run| run.plays.windows(2).map(|w| (&w[0], &w[1])))
}

/// The share of changes that would satisfy `test` if each set were played in
/// a random order, among changes where `test` can answer. In a random order
/// of `n` plays each of the `n - 1` changes is equally likely to be any
/// ordered pair, so a set of `n` expects `matching pairs / n`.
fn by_chance(sets: &[&Run], test: impl Fn(&Play, &Play) -> Option<bool>) -> Option<f64> {
    let (mut yes, mut known) = (0.0, 0.0);
    for run in sets {
        let weight = 1.0 / run.plays.len() as f64;
        for (i, a) in run.plays.iter().enumerate() {
            for (j, b) in run.plays.iter().enumerate() {
                if i != j
                    && let Some(answer) = test(a, b)
                {
                    known += weight;
                    yes += if answer { weight } else { 0.0 };
                }
            }
        }
    }
    (known > 0.0).then(|| yes / known)
}

/// The chance of at least `k` successes among independent tries.
fn at_least(k: usize, chances: impl Iterator<Item = f64>) -> f64 {
    let mut fewer = vec![0.0; k];
    fewer[0] = 1.0;
    for p in chances {
        for i in (0..k).rev() {
            let from_below = if i > 0 { fewer[i - 1] * p } else { 0.0 };
            fewer[i] = fewer[i] * (1.0 - p) + from_below;
        }
    }
    (1.0 - fewer.iter().sum::<f64>()).max(0.0)
}

/// The chance of at least `k` when `expected` is the average (Poisson).
fn poisson_tail(k: usize, expected: f64) -> f64 {
    let mut term = (-expected).exp();
    let mut fewer = 0.0;
    for i in 0..k {
        fewer += term;
        term *= expected / (i + 1) as f64;
    }
    (1.0 - fewer).max(0.0)
}

/// Share of plays from the top `share` of tracks. `groups` are plays per
/// track and how many tracks have that many, most plays first.
fn top_share(groups: &[(f64, f64)], share: f64) -> f64 {
    let tracks: f64 = groups.iter().map(|(_, n)| n).sum();
    let plays: f64 = groups.iter().map(|(k, n)| k * n).sum();
    let mut left = tracks * share;
    let mut taken = 0.0;
    for (k, n) in groups {
        let take = left.min(*n);
        taken += take * k;
        left -= take;
        if left <= 0.0 {
            break;
        }
    }
    (taken / plays).min(1.0)
}

fn gini(groups: &[(f64, f64)]) -> f64 {
    let tracks: f64 = groups.iter().map(|(_, n)| n).sum();
    let plays: f64 = groups.iter().map(|(k, n)| k * n).sum();
    let (mut area, mut height) = (0.0, 0.0);
    for (k, n) in groups {
        let next = height + k * n / plays;
        area += f64::midpoint(height, next) * n / tracks;
        height = next;
    }
    2.0 * area - 1.0
}

/// How many tracks to pick from at random, `plays` times, so that `tracks` of
/// them get played. Comparing with only the played tracks would be unfair:
/// each of those was played at least once, and random picks miss some.
fn crate_size(tracks: f64, plays: f64) -> f64 {
    let played = |size: f64| -size * (plays * (-1.0 / size).ln_1p()).exp_m1();
    let (mut low, mut high) = (tracks, tracks * 2.0);
    while played(high) < tracks && high < 1e12 {
        high *= 2.0;
    }
    for _ in 0..100 {
        let middle = f64::midpoint(low, high);
        if played(middle) < tracks {
            low = middle;
        } else {
            high = middle;
        }
    }
    high
}

fn concentration(counts: &[usize]) -> Option<Concentration> {
    let plays: usize = counts.iter().sum();
    if plays < minimum::CONCENTRATION_PLAYS || counts.len() < 2 {
        return None;
    }
    let mut actual: Vec<(f64, f64)> = count_by(counts.iter().copied())
        .into_iter()
        .map(|(k, n)| (k as f64, n as f64))
        .collect();
    actual.sort_by(|a, b| b.0.total_cmp(&a.0));
    // With random picks a track's plays are binomial. Those never picked
    // aren't in the history, so they are left out.
    let (tracks, total) = (counts.len() as f64, plays as f64);
    let size = crate_size(tracks, total);
    let p = 1.0 / size;
    let mut term = (total * (-p).ln_1p()).exp();
    let mut chance = Vec::new();
    for k in 0..=plays {
        if k > 0 {
            chance.push((k as f64, size * term));
        }
        term *= (total - k as f64) / (k as f64 + 1.0) * p / (1.0 - p);
        if k as f64 > total * p && term * size < 1e-12 {
            break;
        }
    }
    chance.reverse();
    let squares: f64 = counts.iter().map(|k| (k * k) as f64).sum();
    Some(Concentration {
        curve: (0..=20)
            .map(|i| {
                let share = f64::from(i) / 20.0;
                ConcentrationPoint {
                    tracks: share,
                    plays: top_share(&actual, share),
                    by_chance: top_share(&chance, share),
                }
            })
            .collect(),
        top_tenth: top_share(&actual, 0.1),
        top_tenth_by_chance: top_share(&chance, 0.1),
        gini: gini(&actual),
        gini_by_chance: gini(&chance),
        effective_tracks: total * total / squares,
        effective_tracks_by_chance: total / (1.0 + (total - 1.0) * p),
    })
}

fn bpm_moves(sets: &[&Run]) -> BpmMoves {
    let step = |a: &Play, b: &Play| Some((bpm_step(a.bpm?, b.bpm?).exp2() - 1.0) * 100.0);
    let within = |percent: f64| percent.abs() <= 6.0;
    let moves: Vec<f64> = changes(sets).filter_map(|(a, b)| step(a, b)).collect();
    let edges: Vec<f64> = (-5..=5).map(|i| f64::from(i) * 2.0 + 0.0).collect();
    let show = |percent: f64| format!("{percent:+.0}%").replace("+0%", "0%");
    BpmMoves {
        changes: moves.len(),
        faster: moves.iter().filter(|m| **m > 1e-9).count(),
        slower: moves.iter().filter(|m| **m < -1e-9).count(),
        same: moves.iter().filter(|m| m.abs() <= 1e-9).count(),
        within_six: moves.iter().filter(|m| within(**m)).count(),
        within_six_by_chance: by_chance(sets, |a, b| step(a, b).map(within)),
        bins: bins(&edges, labels(&edges, show), moves.into_iter()),
    }
}

fn key_moves(sets: &[&Run]) -> KeyMoves {
    let mut out = KeyMoves::default();
    let mut matrix: BTreeMap<(u8, u8), usize> = BTreeMap::new();
    for (a, b) in changes(sets) {
        let (Some(from), Some(to)) = (a.key, b.key) else {
            continue;
        };
        out.changes += 1;
        *matrix
            .entry((from.wheel_rank(), to.wheel_rank()))
            .or_default() += 1;
        if from == to {
            out.same += 1;
        } else if from.is_camelot_adjacent(to) {
            if from.minor == to.minor {
                out.step += 1;
            } else {
                out.relative += 1;
            }
        }
    }
    out.near_by_chance = by_chance(sets, |a, b| Some(a.key?.is_camelot_adjacent(b.key?)));
    out.matrix = matrix
        .into_iter()
        .map(|((from, to), changes)| KeyMove { from, to, changes })
        .collect();
    out
}

fn decade(track: &Track) -> Option<String> {
    let year = track.tags.year.or_else(|| {
        track
            .tags
            .release_date
            .as_deref()
            .and_then(|date| date.get(..4))
            .and_then(|year| year.parse().ok())
    })?;
    (1900..2100)
        .contains(&year)
        .then(|| format!("{}s", year / 10 * 10))
}

fn text(value: Option<&String>) -> Option<String> {
    value
        .map(|v| v.trim())
        // Written by software that has no better answer.
        .filter(|v| !matches!(fold(v).as_str(), "" | "other" | "unknown" | "none"))
        .map(str::to_owned)
}

fn owned_value(field: OwnedField, track: &Track) -> Option<String> {
    match field {
        OwnedField::Bpm => track.key_bpm.bpm.map(|bpm| {
            let low = (bpm / 5.0).floor() * 5.0;
            format!("{low} to {}", low + 5.0)
        }),
        OwnedField::Key => track.key_bpm.key.as_ref()?.camelot.clone(),
        OwnedField::Decade => decade(track),
        OwnedField::Artist => text(track.tags.artist.as_ref()),
        OwnedField::Label => text(track.tags.label.as_ref()),
        OwnedField::Genre => text(track.tags.genre.as_ref()),
    }
}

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

    fn set_row(&self, scope: &Scope, first_runs: &HashMap<usize, i64>, run: &Run) -> PlayedSet {
        let songs = run.songs();
        let before: Vec<&Run> = scope
            .record
            .iter()
            .filter(|r| r.is_set)
            .take_while(|r| r.plays[0].loaded_at < run.plays[0].loaded_at)
            .collect();
        let bpms = || run.plays.iter().filter_map(|play| play.bpm);
        let keys = key_moves(&[run]);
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
            key_changes: keys.changes,
            key_changes_near: keys.near(),
            new_tracks: songs
                .iter()
                .filter(|song| first_runs.get(song) == Some(&run.id))
                .count(),
            early: before.len() < minimum::EARLY_SETS,
            shared_with_previous: before
                .last()
                .map(|previous| previous.songs().intersection(&songs).count()),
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
        if let Some((first, last)) = ends {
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

    fn record(&self, library: &Library, scope: &Scope) -> Result<HistoryRecord, CoreError> {
        let reasons = count_by(scope.verdicts.iter().filter_map(|v| *v));
        let mut not_counted: Vec<NotCountedEntries> = reasons
            .into_iter()
            .map(|(reason, entries)| NotCountedEntries { reason, entries })
            .collect();
        not_counted.sort_by_key(|row| row.reason);
        let entries = count_by(self.matches.iter().map(|(_, method)| *method));
        let plays = count_by(scope.plays().map(|play| self.matches[play.entry].1));
        let edges = [
            5.0, 10.0, 20.0, 30.0, 45.0, 60.0, 90.0, 120.0, 180.0, 240.0, 300.0, 420.0, 600.0,
            1200.0, 3600.0,
        ];
        let on_deck = self.entries.iter().filter_map(|stored| {
            let entry = &stored.entry;
            let released = entry
                .released_at
                .filter(|_| entry.marked_played != Some(false))?;
            Some((released - entry.loaded_at) as f64 / 1000.0)
        });
        let date =
            |at: usize| date_of(&self.local(self.entries[at].entry.loaded_at, self.session_of[at]));
        Ok(HistoryRecord {
            sources: library
                .play_history_sources(super::import::SERATO)?
                .into_iter()
                .map(|source| HistorySourceInfo {
                    path: source.path,
                    imported_at: source.imported_at,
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
            on_deck: bins(&edges, labels(&edges, clock), on_deck),
        })
    }

    fn not_lately(&self, scope: &Scope) -> Vec<NotLately> {
        let sets: Vec<&Run> = scope.sets().collect();
        let mut seen: HashMap<usize, (usize, usize)> = HashMap::new();
        for (at, run) in sets.iter().enumerate() {
            for song in run.songs() {
                let entry = seen.entry(song).or_default();
                entry.0 += 1;
                entry.1 = at;
            }
        }
        let mut out: Vec<NotLately> = seen
            .into_iter()
            .map(|(song, (count, last))| (song, count, last, sets.len() - 1 - last))
            .filter(|(_, count, _, since)| {
                *count >= minimum::REGULAR_SETS && *since >= minimum::SETS_SINCE
            })
            .map(|(song, count, last, sets_since)| NotLately {
                song: self.song(song),
                sets: count,
                last_date: sets[last].date(),
                sets_since,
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
        let mut adjacent: HashMap<(usize, usize), HashSet<i64>> = HashMap::new();
        // Per ordered pair: the chance of being adjacent in each set with both.
        let mut chances: HashMap<(usize, usize), Vec<f64>> = HashMap::new();
        for run in sets {
            for w in run.plays.windows(2) {
                if w[0].song != w[1].song {
                    adjacent
                        .entry((w[0].song, w[1].song))
                        .or_default()
                        .insert(run.id);
                }
            }
            let counts = count_by(run.plays.iter().map(|play| play.song));
            let plays = run.plays.len() as f64;
            for (a, times_a) in &counts {
                for (b, times_b) in &counts {
                    if a != b {
                        // Exact for tracks played once, an upper bound beyond.
                        let chance = ((times_a * times_b) as f64 / plays).min(1.0);
                        chances.entry((*a, *b)).or_default().push(chance);
                    }
                }
            }
        }
        let by_chance = chances
            .values()
            .filter(|sets| sets.len() >= minimum::PAIR_SETS)
            .map(|sets| at_least(minimum::PAIR_SETS, sets.iter().copied()))
            .sum();
        let mut pairs: Vec<PlayedPair> = adjacent
            .into_iter()
            .filter(|(_, sets)| sets.len() >= minimum::PAIR_SETS)
            .map(|((from, to), sets)| PlayedPair {
                from: self.song(from),
                to: self.song(to),
                sets: sets.len(),
                sets_with_both: chances[&(from, to)].len(),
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

    /// Pairs that share more sets than expected. Two tracks in `a` and `b` of
    /// the sets are expected to share `a * b * w`, where `w` accounts for the
    /// sets' sizes: a long set holds more pairs.
    fn together(&self, sets: &[&Run]) -> Together {
        let mut set_songs: Vec<HashSet<usize>> = Vec::new();
        let mut in_sets: HashMap<usize, Vec<usize>> = HashMap::new();
        for (at, run) in sets.iter().enumerate() {
            let songs = run.songs();
            for song in &songs {
                in_sets.entry(*song).or_default().push(at);
            }
            set_songs.push(songs);
        }
        let total: f64 = set_songs.iter().map(|s| s.len() as f64).sum();
        let weight = set_songs
            .iter()
            .map(|s| s.len() as f64 * (s.len() as f64 - 1.0))
            .sum::<f64>()
            / (total * total).max(1.0);
        let mut regulars: Vec<(usize, usize)> = in_sets
            .iter()
            .filter(|(_, sets)| sets.len() >= minimum::PAIR_SETS)
            .map(|(song, sets)| (*song, sets.len()))
            .collect();
        regulars.sort_unstable();
        let mut out = Together::default();
        // Most pairs share the same two counts, so the chance that luck
        // alone passes one is worked out once per combination.
        let mut luck: HashMap<usize, f64> = HashMap::new();
        for (i, (_, a)) in regulars.iter().enumerate() {
            for (_, b) in &regulars[i + 1..] {
                out.tested += 1;
                out.by_luck += *luck.entry(a * b).or_insert_with(|| {
                    let expected = (a * b) as f64 * weight;
                    (minimum::PAIR_SETS..=sets.len())
                        .map(|k| poisson_tail(k, expected))
                        .find(|odds| *odds < TOGETHER_ODDS)
                        .unwrap_or(0.0)
                });
            }
        }
        let regular: HashMap<usize, usize> = regulars.iter().copied().collect();
        let mut shared: HashMap<(usize, usize), usize> = HashMap::new();
        for songs in &set_songs {
            let mut songs: Vec<usize> = songs
                .iter()
                .copied()
                .filter(|song| regular.contains_key(song))
                .collect();
            songs.sort_unstable();
            for (i, a) in songs.iter().enumerate() {
                for b in &songs[i + 1..] {
                    *shared.entry((*a, *b)).or_default() += 1;
                }
            }
        }
        let mut found: Vec<(f64, TogetherPair)> = shared
            .into_iter()
            .filter(|(_, sets)| *sets >= minimum::PAIR_SETS)
            .filter_map(|((a, b), sets)| {
                let expected = (regular[&a] * regular[&b]) as f64 * weight;
                let odds = poisson_tail(sets, expected);
                (odds < TOGETHER_ODDS).then(|| {
                    let pair = TogetherPair {
                        a: self.song(a),
                        b: self.song(b),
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
    pub fn report(
        &self,
        library: &Library,
        query: &HistoryQuery,
    ) -> Result<PlayHistoryReport, CoreError> {
        let scope = self.scope(query)?;
        let sets: Vec<&Run> = scope.sets().collect();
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
            .map(|run| self.set_row(&scope, &first_runs, run))
            .collect();
        let freshness = self.freshness(&scope, &set_rows);
        set_rows.reverse();
        let mut ignored_sets: Vec<PlayedSet> = self
            .all_sets(query.rules)
            .iter()
            .filter(|run| run.label == Some(overtone_library::SetLabel::Ignored))
            .map(|run| self.set_row(&scope, &first_runs, run))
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
        let edges: Vec<f64> = (1..=12)
            .map(|i| f64::from(i) * 30.0)
            .chain([480.0, 600.0])
            .collect();
        let flagged: Vec<&PlayedTrack> = tracks.iter().filter(|t| t.flagged.is_some()).collect();
        Ok(PlayHistoryReport {
            query: query.clone(),
            record: self.record(library, &scope)?,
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
            pace: bins(
                &edges,
                labels(&edges, clock),
                sets.iter().flat_map(|run| pace(run)),
            ),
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
        Ok(Some(SetHistory {
            set: self.set_row(&scope, &first_runs, run),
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

    /// Every entry's play id, for labeling the set `id`.
    pub(super) fn entries_of_set(
        &self,
        query: &HistoryQuery,
        id: i64,
    ) -> Result<Option<Vec<i64>>, CoreError> {
        let scope = self.scope(&HistoryQuery {
            set: Some(id),
            ..query.clone()
        })?;
        Ok(scope.sets().next().map(|run| {
            run.plays
                .iter()
                .map(|play| self.entries[play.entry].id)
                .collect()
        }))
    }

    /// Every entry in the query's dates, newest first. With a filter on sets,
    /// only entries that count in one of them.
    pub fn log(&self, query: &HistoryQuery) -> Result<Vec<HistoryLogRow>, CoreError> {
        let scope = self.scope(query)?;
        let counted: HashSet<usize> = scope.plays().map(|play| play.entry).collect();
        let sets_only = query.sets != super::SetFilter::All || query.set.is_some();
        let mut out = Vec::new();
        for (at, stored) in self.entries.iter().enumerate().rev() {
            let entry = &stored.entry;
            let local = self.local(entry.loaded_at, self.session_of[at]);
            let date = date_of(&local);
            let verdict = scope.verdicts[at];
            // A play goes where its set goes, which may have started the day
            // before. Anything else goes by its own date.
            let shown = if verdict.is_none() {
                counted.contains(&at)
            } else {
                !sets_only
                    && query.from.as_ref().is_none_or(|from| &date >= from)
                    && query.to.as_ref().is_none_or(|to| &date <= to)
            };
            if !shown {
                continue;
            }
            let (song, method) = self.matches[at];
            out.push(HistoryLogRow {
                id: stored.id,
                date,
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
            let first_runs = Self::first_runs(&scope);
            let rows: Vec<PlayedSet> = scope
                .sets()
                .map(|run| self.set_row(&scope, &first_runs, run))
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

fn flag(track: &Track) -> Option<QualityVerdict> {
    let quality = track.quality.as_ref()?;
    (quality.verdict.needs_review() && quality.review == ReviewStatus::Unreviewed)
        .then_some(quality.verdict)
}

fn time_of(play: &Play) -> String {
    format!("{:02}:{:02}", play.local.hour(), play.local.minute())
}

fn month_of(play: &Play) -> String {
    format!("{:04}-{:02}", play.local.year(), play.local.month())
}

fn next_month(month: &str) -> String {
    let (year, number) = month.split_once('-').unwrap_or((month, "12"));
    let (year, number): (i32, i32) = (year.parse().unwrap_or(9999), number.parse().unwrap_or(12));
    if number >= 12 {
        format!("{:04}-01", year + 1)
    } else {
        format!("{year:04}-{:02}", number + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chance_of_adjacency_matches_every_order_of_a_short_set() {
        // Every order of six plays: how often is 1 straight after 0?
        fn orders(rest: &mut Vec<usize>, done: &mut Vec<usize>, all: &mut Vec<Vec<usize>>) {
            if rest.is_empty() {
                all.push(done.clone());
            }
            for i in 0..rest.len() {
                let next = rest.remove(i);
                done.push(next);
                orders(rest, done, all);
                done.pop();
                rest.insert(i, next);
            }
        }
        let mut all = Vec::new();
        orders(&mut (0..6).collect(), &mut Vec::new(), &mut all);
        let hits = all
            .iter()
            .filter(|order| order.windows(2).any(|w| w == [0, 1]))
            .count();
        assert_eq!(hits * 6, all.len());
    }

    #[test]
    fn tails_match_hand_worked_values() {
        assert!((at_least(3, [0.5; 3].into_iter()) - 0.125).abs() < 1e-12);
        assert!((at_least(1, [0.1, 0.2].into_iter()) - 0.28).abs() < 1e-12);
        assert!((poisson_tail(1, 0.5) - (1.0 - (-0.5f64).exp())).abs() < 1e-12);
        assert!((poisson_tail(0, 2.0) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn random_picks_play_as_many_tracks_as_the_history_has() {
        // 1,000 picks from 500 tracks play about 432 of them.
        let expected = 500.0 * (1.0 - (1.0f64 - 1.0 / 500.0).powi(1000));
        assert!((crate_size(expected, 1000.0) - 500.0).abs() < 1e-3);
        // Every track once: luck in an endless crate would do the same.
        let once = concentration(&[1; 60]).expect("enough");
        assert!(once.gini_by_chance.abs() < 1e-6, "{once:?}");
        assert!((once.effective_tracks_by_chance - 60.0).abs() < 1e-3);
        for point in &once.curve {
            assert!((point.by_chance - point.tracks).abs() < 1e-6, "{point:?}");
        }
    }

    #[test]
    fn concentration_of_an_even_and_a_lopsided_history() {
        assert!(concentration(&[1; 49]).is_none(), "too few plays");
        let even = concentration(&[5; 20]).expect("enough");
        assert!(even.gini.abs() < 1e-9);
        assert!((even.top_tenth - 0.1).abs() < 1e-9);
        assert!((even.effective_tracks - 20.0).abs() < 1e-9);
        // Even plays are more even than luck would be.
        assert!(even.gini_by_chance > 0.1);
        let lopsided = concentration(&[91, 1, 1, 1, 1, 1, 1, 1, 1, 1]).expect("enough");
        assert!((lopsided.top_tenth - 0.91).abs() < 1e-9);
        assert!(lopsided.gini > 0.8);
        for point in [even.curve[0], lopsided.curve[0]] {
            assert!(point.plays.abs() + point.by_chance.abs() < 1e-9);
        }
        for point in [even.curve[20], lopsided.curve[20]] {
            assert!((point.plays - 1.0).abs() + (point.by_chance - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn values_on_a_bin_edge_go_up() {
        let edges = [10.0, 20.0];
        let found = bins(&edges, labels(&edges, clock), [9.9, 10.0, 20.0].into_iter());
        let counts: Vec<usize> = found.iter().map(|bin| bin.count).collect();
        assert_eq!(counts, [1, 1, 1]);
        assert_eq!(found[1].label, "10 s to 20 s");
    }

    #[test]
    fn months_roll_over_the_year() {
        assert_eq!(next_month("2024-12"), "2025-01");
        assert_eq!(next_month("2024-09"), "2024-10");
    }
}
