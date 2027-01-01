//! Pure combinatorics and summary math for play-history statistics.

use std::collections::HashMap;

pub(super) fn count_by<K: std::hash::Hash + Eq>(
    items: impl IntoIterator<Item = K>,
) -> HashMap<K, usize> {
    let mut counts = HashMap::new();
    for item in items {
        *counts.entry(item).or_default() += 1;
    }
    counts
}

pub(super) fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len() % 2 == 1 {
        values[middle]
    } else {
        f64::midpoint(*values.get(middle.checked_sub(1)?)?, values[middle])
    })
}

/// The chance of at least `k` successes among independent tries.
pub(super) fn at_least(k: usize, chances: impl Iterator<Item = f64>) -> f64 {
    let mut stack = [0.0; 8];
    let mut heap = Vec::new();
    let fewer: &mut [f64] = if k <= stack.len() {
        &mut stack[..k]
    } else {
        heap.resize(k, 0.0);
        &mut heap
    };
    fewer[0] = 1.0;
    for p in chances {
        for i in (0..k).rev() {
            let from_below = if i > 0 { fewer[i - 1] * p } else { 0.0 };
            fewer[i] = fewer[i] * (1.0 - p) + from_below;
        }
    }
    (1.0 - fewer.iter().sum::<f64>()).max(0.0)
}

/// `out[k]` is the sum of the products of every `k` of `weights`, up to
/// `most`.
fn products(weights: impl Iterator<Item = f64>, most: usize) -> Vec<f64> {
    let mut out = vec![0.0; most + 1];
    out[0] = 1.0;
    for weight in weights {
        for k in (1..=most).rev() {
            out[k] += out[k - 1] * weight;
        }
    }
    out
}

/// What luck alone would give two tracks: sets keep their sizes and tracks
/// keep their number of sets, and nothing else is kept.
pub(super) struct Luck {
    /// How strongly each set draws a track. Longer sets draw more.
    weights: Vec<f64>,
    /// The same for a set that has the other track already, which takes one
    /// of its places.
    with_other: Vec<f64>,
    /// The most sets any track is in.
    most: usize,
}

/// One track's sets, split from the others.
pub(super) struct Split {
    inside: Vec<f64>,
    outside: Vec<f64>,
    /// Both together, to divide by.
    all: Vec<f64>,
}

impl Luck {
    /// `sizes` are the tracks in each set and `counts` the sets each track is
    /// in. In a random table with those margins, track `t` is in set `s` with
    /// odds of about `x[s] * y[t]`. The fit makes the averages right.
    pub(super) fn new(sizes: &[usize], counts: &[usize]) -> Self {
        let classes: Vec<(f64, f64)> = {
            let mut classes: Vec<_> = count_by(counts.iter().copied()).into_iter().collect();
            classes.sort_unstable();
            classes
                .into_iter()
                .map(|(count, tracks)| (count as f64, tracks as f64))
                .collect()
        };
        let total: f64 = sizes.iter().sum::<usize>() as f64;
        let mut x: Vec<f64> = sizes.iter().map(|n| *n as f64 / total.sqrt()).collect();
        let mut y: Vec<f64> = classes.iter().map(|(d, _)| d / total.sqrt()).collect();
        for _ in 0..200 {
            for (y, (count, _)) in y.iter_mut().zip(&classes) {
                *y = count / x.iter().map(|x| x / (1.0 + x * *y)).sum::<f64>();
            }
            for (x, size) in x.iter_mut().zip(sizes) {
                let pull = |((_, tracks), y): (&(f64, f64), &f64)| tracks * y / (1.0 + *x * y);
                *x = *size as f64 / classes.iter().zip(&y).map(pull).sum::<f64>();
            }
        }
        let most = counts.iter().copied().max().unwrap_or(0);
        // Only the ratios matter from here on. At this scale the products stay
        // within what a float holds, however long the history.
        let scale = (most as f64).min(700.0) / x.iter().sum::<f64>().max(f64::MIN_POSITIVE);
        for x in &mut x {
            *x *= scale;
        }
        let with_other = x
            .iter()
            .zip(sizes)
            .map(|(x, size)| x * (size.saturating_sub(1)) as f64 / (*size).max(1) as f64)
            .collect();
        Self {
            weights: x,
            with_other,
            most,
        }
    }

    pub(super) fn split(&self, sets: &[usize]) -> Split {
        let mut kept = vec![false; self.weights.len()];
        for &at in sets {
            kept[at] = true;
        }
        let inside = products(sets.iter().map(|at| self.with_other[*at]), sets.len());
        let others = self.weights.iter().enumerate();
        let outside = products(
            others.filter(|(at, _)| !kept[*at]).map(|(_, w)| *w),
            self.most,
        );
        let all = (0..=self.most)
            .map(|count| {
                let ways = inside.iter().take(count + 1).enumerate();
                ways.map(|(k, inside)| inside * outside[count - k]).sum()
            })
            .collect();
        Split {
            inside,
            outside,
            all,
        }
    }

    /// The chance of each number of shared sets when one track keeps its sets
    /// and the other's `count` are drawn again.
    #[cfg(test)]
    fn shared(kept: &Split, count: usize) -> Vec<f64> {
        kept.inside
            .iter()
            .take(count + 1)
            .enumerate()
            .map(|(k, inside)| inside * kept.outside[count - k] / kept.all[count])
            .collect()
    }

    /// The chance of each number of shared sets for two tracks, averaged over
    /// which of them is drawn again, so their order doesn't matter.
    #[cfg(test)]
    pub(super) fn pair(a: (&Split, usize), b: (&Split, usize)) -> Vec<f64> {
        let (x, y) = (Self::shared(a.0, b.1), Self::shared(b.0, a.1));
        x.iter()
            .zip(&y)
            .map(|(x, y)| f64::midpoint(*x, *y))
            .collect()
    }

    /// Tail probability at the smallest number of shared sets (`>= min_sets`)
    /// whose tail is strictly below `threshold`, or `0.0` if none passes.
    pub(super) fn pair_by_luck(
        a: (&Split, usize),
        b: (&Split, usize),
        min_sets: usize,
        threshold: f64,
    ) -> f64 {
        let max_k = a.1.min(b.1);
        if max_k < min_sets {
            return 0.0;
        }
        let denom_a = a.0.all[b.1];
        let denom_b = b.0.all[a.1];
        let mut best = 0.0;
        let mut tail = 0.0;
        for k in (min_sets..=max_k).rev() {
            let p_a = a.0.inside[k] * a.0.outside[b.1 - k] / denom_a;
            let p_b = b.0.inside[k] * b.0.outside[a.1 - k] / denom_b;
            tail += f64::midpoint(p_a, p_b);
            if tail < threshold {
                best = tail;
            } else {
                break;
            }
        }
        best
    }

    /// Tail probability for at least `shared_sets` shared sets, together with
    /// the expected number of shared sets.
    pub(super) fn pair_tail_and_expected(
        a: (&Split, usize),
        b: (&Split, usize),
        shared_sets: usize,
    ) -> (f64, f64) {
        let max_k = a.1.min(b.1);
        let denom_a = a.0.all[b.1];
        let denom_b = b.0.all[a.1];
        let mut tail = 0.0;
        let mut expected = 0.0;
        for k in 0..=max_k {
            let p_a = a.0.inside[k] * a.0.outside[b.1 - k] / denom_a;
            let p_b = b.0.inside[k] * b.0.outside[a.1 - k] / denom_b;
            let p = f64::midpoint(p_a, p_b);
            expected += p * (k as f64);
            if k >= shared_sets {
                tail += p;
            }
        }
        (tail, expected)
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
    }

    #[test]
    fn luck_is_exact_for_sets_of_one_size() {
        // 20 sets of 4 places, one track in 5 of them and one in 4. The other
        // track finds 3 places of 4 left in a set that has the first.
        let mut counts = vec![5, 4];
        counts.extend([1; 71]);
        let luck = Luck::new(&[4; 20], &counts);
        let (a, b) = (luck.split(&[0, 1, 2, 3, 4]), luck.split(&[0, 1, 2, 9]));
        let found = Luck::pair((&a, 5), (&b, 4));
        let choose = |n: i32, k: i32| -> f64 {
            (0..k).fold(1.0, |ways, i| ways * f64::from(n - i) / f64::from(i + 1))
        };
        let chance = |kept: i32, drawn: i32, k: i32| {
            let ways = |k: i32| choose(kept, k) * choose(20 - kept, drawn - k) * 0.75_f64.powi(k);
            ways(k) / (0..=drawn).map(ways).sum::<f64>()
        };
        assert_eq!(found.len(), 5);
        for (k, found) in (0..).zip(&found) {
            let exact = f64::midpoint(chance(5, 4, k), chance(4, 5, k));
            assert!((found - exact).abs() < 1e-9, "{k}: {found} {exact}");
        }
        // Zero-allocation helpers agree with the full distribution.
        for threshold in [0.001, 0.05, 0.5] {
            let reference = (3..found.len())
                .map(|sets| found.iter().skip(sets).sum::<f64>())
                .find(|odds| *odds < threshold)
                .unwrap_or(0.0);
            let fast = Luck::pair_by_luck((&a, 5), (&b, 4), 3, threshold);
            assert!(
                (fast - reference).abs() < 1e-12,
                "{threshold}: {fast} vs {reference}"
            );
        }
        for shared in 0..=4 {
            let expected_ref: f64 = found.iter().zip(0..).map(|(p, k)| p * f64::from(k)).sum();
            let tail_ref: f64 = found.iter().skip(shared).sum();
            let (tail, expected) = Luck::pair_tail_and_expected((&a, 5), (&b, 4), shared);
            assert!((tail - tail_ref).abs() < 1e-12);
            assert!((expected - expected_ref).abs() < 1e-12);
        }
    }

    /// Random tables with the same set sizes and plays per track, made by
    /// swapping, which assumes nothing about the arithmetic it checks.
    #[test]
    fn luck_agrees_with_shuffled_sets() {
        let mut seed = 12_345_u64;
        let mut random = move |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from(seed >> 33).expect("fits") % below
        };
        // 40 sets of 5 to 60 places. A few tracks are far more common.
        let (tracks, mut table) = (150, vec![vec![false; 150]; 40]);
        for (at, set) in table.iter_mut().enumerate() {
            for _ in 0..5 + (at * at) % 55 {
                let song = random(tracks).min(random(tracks));
                set[song] = true;
            }
        }
        let sizes: Vec<usize> = table
            .iter()
            .map(|set| set.iter().filter(|x| **x).count())
            .collect();
        let counts: Vec<usize> = (0..tracks)
            .map(|song| table.iter().filter(|set| set[song]).count())
            .collect();
        // A common track with each of the others.
        let common = (0..tracks).max_by_key(|song| counts[*song]).expect("one");
        let others: Vec<usize> = (0..tracks)
            .filter(|song| *song != common && counts[*song] >= 4)
            .collect();
        let shuffles = 400;
        let (mut expected, mut found) = ([0.0; 3], [0.0; 3]);
        let luck = Luck::new(&sizes, &counts);
        for _ in 0..shuffles {
            for _ in 0..3_000 {
                let (a, b, x, y) = (random(40), random(40), random(tracks), random(tracks));
                if table[a][x] && table[b][y] && !table[a][y] && !table[b][x] {
                    (table[a][x], table[b][y]) = (false, false);
                    (table[a][y], table[b][x]) = (true, true);
                }
            }
            let sets =
                |song: usize| -> Vec<usize> { (0..40).filter(|at| table[*at][song]).collect() };
            let kept = sets(common);
            let kept_split = luck.split(&kept);
            for other in &others {
                let theirs = sets(*other);
                let shared = theirs.iter().filter(|at| kept.contains(at)).count();
                let split = luck.split(&theirs);
                let chances = Luck::pair((&kept_split, kept.len()), (&split, theirs.len()));
                for (at, least) in [2, 3, 4].into_iter().enumerate() {
                    found[at] += f64::from(u8::from(shared >= least));
                    expected[at] += chances.iter().skip(least).sum::<f64>();
                }
            }
        }
        for (expected, found) in expected.iter().zip(&found) {
            let ratio = expected / found;
            assert!((0.97..1.03).contains(&ratio), "{expected} against {found}");
        }
    }
}
