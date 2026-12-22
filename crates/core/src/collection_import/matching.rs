use std::collections::BTreeMap;
use std::sync::LazyLock;

use caseless::Caseless;
use overtone_model::{Vibe, VibeId, VibePath};
use serde::Deserialize;
use strsim::damerau_levenshtein;
use unicode_normalization::UnicodeNormalization;

use super::types::{CollectionLabelMatch, LabelMatchKind};

pub(super) fn comparison_label(label: &str) -> String {
    label
        .nfd()
        .default_case_fold()
        .nfc()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Deserialize)]
struct GenreDictionary {
    genres: Vec<Genre>,
}

#[derive(Deserialize)]
struct Genre {
    key: String,
    label: String,
    aliases: Vec<String>,
}

static ALIASES: LazyLock<BTreeMap<String, (&'static str, &'static str)>> = LazyLock::new(|| {
    static DATA: LazyLock<GenreDictionary> = LazyLock::new(|| {
        serde_json::from_str(include_str!("genre_aliases.json")).expect("bundled genre aliases")
    });
    DATA.genres
        .iter()
        .flat_map(|genre| {
            std::iter::once(&genre.label)
                .chain(&genre.aliases)
                .map(|label| {
                    (
                        comparison_label(label),
                        (genre.key.as_str(), genre.label.as_str()),
                    )
                })
        })
        .collect()
});

#[derive(Clone, Debug)]
pub(super) struct LabelCandidate {
    label: String,
    key: String,
    target: Option<VibeId>,
    track_count: usize,
}

impl LabelCandidate {
    pub(super) fn new(label: &str, target: Option<VibeId>, track_count: usize) -> Self {
        Self {
            label: label.to_owned(),
            key: comparison_label(label),
            target,
            track_count,
        }
    }

    pub(super) fn for_vibe(vibe: &Vibe) -> Self {
        Self::new(
            vibe.path.segments().last().expect("vibe label"),
            Some(vibe.id),
            0,
        )
    }

    fn suggestion(&self, kind: LabelMatchKind) -> CollectionLabelMatch {
        CollectionLabelMatch {
            label: self.label.clone(),
            target: self.target,
            kind,
        }
    }
}

pub(super) fn parent_key(path: &VibePath) -> String {
    let slug = path.slug();
    slug.rsplit_once('/')
        .map_or("", |(parent, _)| parent)
        .to_owned()
}

fn typo_score(input: &str, candidate: &str) -> Option<f64> {
    let input_len = input.chars().count();
    let candidate_len = candidate.chars().count();
    let max = input_len.max(candidate_len);
    if input_len.min(candidate_len) < 5
        || input_len.abs_diff(candidate_len) > 2
        || input.split_whitespace().count() != candidate.split_whitespace().count()
        || !input
            .chars()
            .filter(|ch| ch.is_numeric())
            .eq(candidate.chars().filter(|ch| ch.is_numeric()))
    {
        return None;
    }
    let distance = damerau_levenshtein(input, candidate);
    // Vibe paths are limited to 200 characters before they're written.
    let distance = f64::from(u32::try_from(distance).ok()?);
    let max = f64::from(u32::try_from(max).ok()?);
    let score = 1.0 - distance / max;
    (distance <= 2.0 && score >= 0.84).then_some(score)
}

/// Exact normalization outranks the reviewed aliases. Typos are compared
/// only within the collection's current destination parent.
pub(super) fn suggest(
    label: &str,
    candidates: &[&LabelCandidate],
    source_count: usize,
    genre_context: bool,
) -> Vec<CollectionLabelMatch> {
    let key = comparison_label(label);
    if candidates
        .iter()
        .any(|candidate| candidate.target.is_some() && candidate.label == label)
    {
        return Vec::new();
    }
    let exact: Vec<_> = candidates
        .iter()
        .filter(|candidate| candidate.key == key && candidate.label != label)
        .map(|candidate| candidate.suggestion(LabelMatchKind::SameName))
        .collect();
    if !exact.is_empty() {
        return prefer_existing(exact);
    }

    if genre_context && let Some(&(genre, canonical)) = ALIASES.get(&key) {
        let aliases: Vec<_> = candidates
            .iter()
            .filter(|candidate| {
                candidate.key != key
                    && ALIASES
                        .get(&candidate.key)
                        .is_some_and(|&(id, _)| id == genre)
            })
            .map(|candidate| candidate.suggestion(LabelMatchKind::GenreAlias))
            .collect();
        if aliases.iter().any(|choice| choice.target.is_some()) {
            return prefer_existing(aliases);
        }
        if !aliases.is_empty() && label != canonical {
            return vec![CollectionLabelMatch {
                label: canonical.to_owned(),
                target: None,
                kind: LabelMatchKind::GenreAlias,
            }];
        }
        return Vec::new();
    }

    // Use one score per spelling or known alias family. An exact match to a
    // candidate already handled as a live vibe doesn't need a typo suggestion.
    if candidates
        .iter()
        .any(|candidate| candidate.target.is_some() && candidate.key == key)
    {
        return Vec::new();
    }
    let mut ranked = BTreeMap::<String, (f64, &LabelCandidate)>::new();
    for &candidate in candidates.iter().filter(|candidate| candidate.key != key) {
        if candidate.target.is_none()
            && (!genre_context || !ALIASES.contains_key(&candidate.key))
            && candidate.track_count < source_count.saturating_mul(2).max(3)
        {
            continue;
        }
        let Some(score) = typo_score(&key, &candidate.key) else {
            continue;
        };
        let concept = if genre_context {
            ALIASES
                .get(&candidate.key)
                .map_or(candidate.key.as_str(), |&(id, _)| id)
        } else {
            candidate.key.as_str()
        };
        ranked
            .entry(concept.to_owned())
            .and_modify(|old| {
                let better = score
                    .total_cmp(&old.0)
                    .then_with(|| candidate.target.is_some().cmp(&old.1.target.is_some()))
                    .then_with(|| old.1.label.cmp(&candidate.label))
                    .then_with(|| old.1.target.cmp(&candidate.target));
                if better.is_gt() {
                    *old = (score, candidate);
                }
            })
            .or_insert((score, candidate));
    }
    let mut ranked: Vec<_> = ranked.into_values().collect();
    ranked.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.label.cmp(&right.1.label))
    });
    let Some(&(best, _)) = ranked.first() else {
        return Vec::new();
    };
    ranked
        .into_iter()
        .take(3)
        .take_while(|(score, _)| best - score <= 0.06)
        .map(|(_, candidate)| candidate.suggestion(LabelMatchKind::PossibleTypo))
        .collect()
}

fn prefer_existing(mut suggestions: Vec<CollectionLabelMatch>) -> Vec<CollectionLabelMatch> {
    suggestions.sort_by(|a, b| {
        b.target
            .is_some()
            .cmp(&a.target.is_some())
            .then_with(|| a.label.cmp(&b.label))
            .then_with(|| a.target.cmp(&b.target))
    });
    if suggestions
        .first()
        .is_some_and(|item| item.target.is_some())
    {
        suggestions.retain(|choice| choice.target.is_some());
    }
    suggestions.dedup();
    suggestions.truncate(3);
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_casefold_preserves_meaningful_differences() {
        for (a, b) in [
            (" Énergie ", "E\u{301}NERGIE"),
            ("Straße", "STRASSE"),
            ("ΟΣ", "Ος"),
            ("DnB", "dnb"),
        ] {
            assert_eq!(comparison_label(a), comparison_label(b));
        }
        for (a, b) in [
            ("Bass", "Bass House"),
            ("CD1", "CD2"),
            ("DnB", "ＤｎＢ"),
            ("Réglage", "Reglage"),
        ] {
            assert_ne!(comparison_label(a), comparison_label(b));
        }
    }

    #[test]
    fn alias_and_typo_are_distinct_suggestions() {
        let candidates = [
            &LabelCandidate::new("DnB", Some(VibeId(1)), 0),
            &LabelCandidate::new("Drum and Bass", None, 3),
            &LabelCandidate::new("UK Garage", Some(VibeId(2)), 0),
            &LabelCandidate::new("CD2", None, 3),
        ];
        for label in ["D&B", "Drum n Bass", "Drum and Bass"] {
            let matches = suggest(label, &candidates, 1, true);
            assert_eq!(matches[0].target, Some(VibeId(1)));
            assert_eq!(matches[0].kind, LabelMatchKind::GenreAlias);
        }
        assert_eq!(
            suggest("Drmu and Bass", &candidates, 1, true)[0].kind,
            LabelMatchKind::PossibleTypo
        );
        for label in ["Garage", "Bass", "Liquid DnB", "CD1"] {
            assert!(suggest(label, &candidates, 1, true).is_empty());
        }
        assert!(suggest("Drum n Bass", &candidates[..1], 1, false).is_empty());
    }
}
