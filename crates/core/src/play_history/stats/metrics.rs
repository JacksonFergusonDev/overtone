//! Concentration, pace, and BPM/key transition metrics.

use std::collections::BTreeMap;

use super::super::matching::bpm_step;
use super::super::plays::{Play, Run};
use super::super::report::{
    BpmMoves, Concentration, ConcentrationPoint, HistoryBin, KeyMove, KeyMoves, minimum,
};
use super::format::{bins, labels};
use super::math::count_by;

pub(super) fn pace(run: &Run) -> impl Iterator<Item = f64> {
    run.plays
        .windows(2)
        .map(|w| (w[1].loaded_at - w[0].loaded_at) as f64 / 1000.0)
}

pub(super) fn changes<'a>(sets: &'a [&'a Run]) -> impl Iterator<Item = (&'a Play, &'a Play)> {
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

pub(super) fn concentration(counts: &[usize]) -> Option<Concentration> {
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

pub(super) fn bpm_moves(sets: &[&Run]) -> BpmMoves {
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
        bins: {
            let same = |m: &f64| m.abs() <= 1e-9;
            let count = moves.iter().filter(|m| same(m)).count();
            let moved = moves.iter().copied().filter(|m| !same(m));
            let mut bins = bins(&edges, labels(&edges, show), moved);
            // No change at all is common enough to hide the direction of the
            // small ones, so it stands between slower and faster.
            let middle = bins.len() / 2;
            bins.insert(
                middle,
                HistoryBin {
                    label: "Same".to_owned(),
                    count,
                },
            );
            bins
        },
    }
}

/// Consecutive key changes in one set: `(known, near)`.
pub(super) fn set_key_changes(run: &Run) -> (usize, usize) {
    let (mut changes, mut near) = (0, 0);
    for w in run.plays.windows(2) {
        if let (Some(from), Some(to)) = (w[0].key, w[1].key) {
            changes += 1;
            if from.is_camelot_adjacent(to) {
                near += 1;
            }
        }
    }
    (changes, near)
}

/// Share of random-order key changes that land on a near Camelot key, counted
/// in O(N + 24) per set using the 24 Camelot wheel ranks.
fn key_near_by_chance(sets: &[&Run]) -> Option<f64> {
    let (mut yes, mut known) = (0.0, 0.0);
    for run in sets {
        let mut counts = [0usize; 24];
        let mut total = 0usize;
        for play in &run.plays {
            if let Some(key) = play.key {
                counts[usize::from(key.wheel_rank())] += 1;
                total += 1;
            }
        }
        if total < 2 {
            continue;
        }
        let weight = 1.0 / run.plays.len() as f64;
        known += (total * (total - 1)) as f64 * weight;
        let mut near_pairs = 0usize;
        for (r, &c) in counts.iter().enumerate() {
            if c == 0 {
                continue;
            }
            let num = r / 2;
            let mode = r % 2;
            let prev = ((num + 11) % 12) * 2 + mode;
            let next = ((num + 1) % 12) * 2 + mode;
            let rel = num * 2 + (1 - mode);
            near_pairs += c * (c - 1 + counts[prev] + counts[next] + counts[rel]);
        }
        yes += near_pairs as f64 * weight;
    }
    (known > 0.0).then(|| yes / known)
}

pub(super) fn key_moves(sets: &[&Run]) -> KeyMoves {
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
    out.near_by_chance = key_near_by_chance(sets);
    out.matrix = matrix
        .into_iter()
        .map(|((from, to), changes)| KeyMove { from, to, changes })
        .collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
