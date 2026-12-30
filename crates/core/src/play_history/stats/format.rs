//! Display, binning, tag-value, and date/time formatting helpers for play-history statistics.

use overtone_model::{QualityVerdict, ReviewStatus, Track};

use super::super::matching::fold;
use super::super::plays::Play;
use super::super::report::{HistoryBin, OwnedField};

/// Bins of `edges`, with one below the first and one from the last up.
pub(super) fn bins(
    edges: &[f64],
    labels: Vec<String>,
    values: impl Iterator<Item = f64>,
) -> Vec<HistoryBin> {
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
pub(super) fn labels(edges: &[f64], show: impl Fn(f64) -> String) -> Vec<String> {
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
    } else if seconds % 60.0 == 0.0 {
        format!("{} min", seconds / 60.0)
    } else {
        format!("{}:{:02} min", (seconds / 60.0).floor(), seconds % 60.0)
    }
}

/// Half minutes up to ten, so every bar but the last covers the same time.
pub(super) fn times(values: impl Iterator<Item = f64>) -> Vec<HistoryBin> {
    let edges: Vec<f64> = (1..=20).map(|i| f64::from(i) * 30.0).collect();
    bins(&edges, labels(&edges, clock), values)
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

pub(super) fn owned_value(field: OwnedField, track: &Track) -> Option<String> {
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

pub(super) fn flag(track: &Track) -> Option<QualityVerdict> {
    let quality = track.quality.as_ref()?;
    (quality.verdict.needs_review() && quality.review == ReviewStatus::Unreviewed)
        .then_some(quality.verdict)
}

pub(super) fn time_of(play: &Play) -> String {
    format!("{:02}:{:02}", play.local.hour(), play.local.minute())
}

pub(super) fn month_of(play: &Play) -> String {
    format!("{:04}-{:02}", play.local.year(), play.local.month())
}

pub(super) fn months_between(first: &str, last: &str) -> i32 {
    let number = |month: &str| {
        let (year, month) = month.split_once('-')?;
        Some(year.parse::<i32>().ok()? * 12 + month.parse::<i32>().ok()?)
    };
    number(last)
        .zip(number(first))
        .map_or(i32::MAX, |(last, first)| last - first)
}

pub(super) fn next_month(month: &str) -> String {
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
    fn one_wrong_date_does_not_make_centuries_of_months() {
        assert_eq!(months_between("2023-11", "2024-02"), 3);
        assert_eq!(months_between("0001-01", "9999-12") / 12, 9998);
    }

    #[test]
    fn values_on_a_bin_edge_go_up() {
        let edges = [10.0, 20.0];
        let found = bins(&edges, labels(&edges, clock), [9.9, 10.0, 20.0].into_iter());
        let counts: Vec<usize> = found.iter().map(|bin| bin.count).collect();
        assert_eq!(counts, [1, 1, 1]);
        assert_eq!(found[1].label, "10 s to 20 s");
        // Ten minutes and more is the only bar that covers another width.
        let found = times([29.0, 30.0, 599.0, 600.0, 9000.0].into_iter());
        assert_eq!(found.len(), 21);
        assert_eq!((found[0].count, found[1].count), (1, 1));
        assert_eq!((found[19].count, found[20].count), (1, 2));
        assert_eq!(found[20].label, "10 min or more");
    }

    #[test]
    fn months_roll_over_the_year() {
        assert_eq!(next_month("2024-12"), "2025-01");
        assert_eq!(next_month("2024-09"), "2024-10");
    }
}
