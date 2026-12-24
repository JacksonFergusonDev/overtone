//! Shared Unicode comparison and reviewed whole-label genre aliases.
//! These lookup keys never replace a user's tag, source path or vibe name.
use std::collections::BTreeMap;
use std::sync::LazyLock;

use caseless::Caseless;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

pub(crate) fn comparison_label(label: &str) -> String {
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
        serde_json::from_str(include_str!("collection_import/genre_aliases.json"))
            .expect("bundled genre aliases")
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

/// Return a stable genre ID and display name for a folded, complete label.
pub(crate) fn genre_alias(key: &str) -> Option<(&'static str, &'static str)> {
    ALIASES.get(key).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_aliases_have_only_one_meaning() {
        let data: GenreDictionary =
            serde_json::from_str(include_str!("collection_import/genre_aliases.json")).unwrap();
        for genre in data.genres {
            for name in std::iter::once(genre.label).chain(genre.aliases) {
                assert_eq!(genre_alias(&comparison_label(&name)).unwrap().0, genre.key);
            }
        }
        for label in ["Garage", "Liquid DnB", "Bass"] {
            assert_eq!(genre_alias(&comparison_label(label)), None);
        }
    }
}
