//! Metadata lookup: search MusicBrainz, Discogs, and AcoustID for a track
//! and turn the best match into suggestions.
//!
//! Lookups only ever produce [`NewSuggestion`]s. They never write tags or
//! change a track; the DJ reviews every suggestion (see
//! `overtone_library::metadata`). Providers only fill factual fields
//! (label, catalog number, release date, ISRC, album, track number, and the
//! store's genre as `store_genre`), never Comment, Grouping, or Genre.

pub mod acoustid;
pub mod discogs;
mod http;
pub mod matching;
pub mod musicbrainz;

use overtone_model::{MetadataField, NewSuggestion};
use thiserror::Error;

pub use http::{DEFAULT_RATE_LIMITS, Http, HttpResponse, UreqHttp};

#[derive(Debug, Error)]
pub enum LookupError {
    #[error("couldn't reach {provider}: {message}")]
    Network {
        provider: &'static str,
        message: String,
    },
    #[error("{provider} answered {status}: {message}")]
    Status {
        provider: &'static str,
        status: u16,
        message: String,
    },
    #[error("{provider} sent a response Overtone couldn't read: {message}")]
    BadResponse {
        provider: &'static str,
        message: String,
    },
    #[error("{provider} needs {what}")]
    NotConfigured {
        provider: &'static str,
        what: &'static str,
    },
}

/// What Overtone knows about a track when it searches.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    pub title: String,
    pub artist: String,
    pub duration_secs: Option<u64>,
}

impl Query {
    pub fn artists(&self) -> Vec<String> {
        matching::split_artists(&self.artist)
    }
}

/// One search result from a provider.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub provider: &'static str,
    /// The provider's record ID, such as a MusicBrainz recording MBID.
    pub provider_ref: String,
    pub title: String,
    pub artists: Vec<String>,
    pub duration_secs: Option<u64>,
    /// The provider's comment that tells same-titled recordings apart
    /// (MusicBrainz's "live", "instrumental", "radio edit"), if it has one.
    pub disambiguation: Option<String>,
    /// Field values the candidate carries.
    pub fields: Vec<(MetadataField, String)>,
    /// A score the provider itself gives (AcoustID's fingerprint score),
    /// used instead of title and artist matching.
    pub provider_score: Option<f64>,
    /// The highest confidence this candidate can get, for providers whose
    /// results are less specific (Discogs returns releases, not tracks).
    pub max_confidence: f64,
    /// Tie-breaker between equally good matches; lower is better (an
    /// original single or album before a compilation).
    pub preference: u8,
}

/// A candidate that matched, with its confidence (0 to 1).
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub candidate: Candidate,
    pub confidence: f64,
}

impl Match {
    /// The match's fields as suggestions for the library.
    pub fn suggestions(&self) -> Vec<NewSuggestion> {
        self.candidate
            .fields
            .iter()
            .filter(|(field, value)| field.accepts_lookups() && !value.trim().is_empty())
            .map(|(field, value)| NewSuggestion {
                field: *field,
                value: value.trim().to_string(),
                provider: self.candidate.provider.to_string(),
                provider_ref: Some(self.candidate.provider_ref.clone()),
                confidence: Some(self.confidence),
            })
            .collect()
    }
}

/// Every candidate that matches, best first, with its confidence.
///
/// Following OneTagger's rules: the duration must be within 30 s, an artist
/// must match, and the title must match exactly after cleaning or fuzzily at
/// `strictness` or better. On top of that (see [`matching`]), a candidate
/// naming another version of the track (a remix, an instrumental, a live
/// take) is ruled out, and the confidence is the title score times the
/// artist score times a penalty for a length gap beyond 10 s. Candidates
/// with a provider score (fingerprint matches) skip the title and artist
/// checks.
///
/// Equal confidences are ordered by the closest duration (gaps within 3 s
/// count as equal, so the DJ's exact version, extended or radio edit, wins),
/// then by the more original release, then by the provider's order.
pub fn ranked_matches(query: &Query, candidates: Vec<Candidate>, strictness: f64) -> Vec<Match> {
    let artists = query.artists();
    let mut matches: Vec<Match> = Vec::new();
    for candidate in candidates {
        if !matching::match_duration(query.duration_secs, candidate.duration_secs) {
            continue;
        }
        let length = matching::duration_factor(query.duration_secs, candidate.duration_secs);
        let confidence = if let Some(score) = candidate.provider_score {
            score
        } else {
            let artist = if artists.is_empty() {
                1.0
            } else {
                match matching::artist_score(&artists, &candidate.artists) {
                    Some(score) => score,
                    None => continue,
                }
            };
            let Some(title) = matching::title_match(
                &query.title,
                &candidate.title,
                candidate.disambiguation.as_deref(),
                strictness,
            ) else {
                continue;
            };
            title * artist * length
        };
        matches.push(Match {
            confidence: confidence.min(candidate.max_confidence),
            candidate,
        });
    }
    let gap = |c: &Candidate| {
        query
            .duration_secs
            .zip(c.duration_secs)
            .map_or(u64::MAX, |(a, b)| a.abs_diff(b))
    };
    // Confidences within a millionth are equal; `sort_by_key` is stable.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    matches.sort_by_key(|m| {
        (
            std::cmp::Reverse((m.confidence * 1e6).round() as u64),
            gap(&m.candidate) / 3,
            m.candidate.preference,
        )
    });
    matches
}

/// The best match, if any (see [`ranked_matches`]).
pub fn best_match(query: &Query, candidates: Vec<Candidate>, strictness: f64) -> Option<Match> {
    ranked_matches(query, candidates, strictness)
        .into_iter()
        .next()
}

/// The contact providers see by default: the maintainer's, set at build
/// time with `OVERTONE_DEFAULT_LOOKUP_CONTACT` (in `.cargo/config.toml`
/// `[env]` or the release build's environment). `None` when unset.
pub const DEFAULT_CONTACT: Option<&str> = option_env!("OVERTONE_DEFAULT_LOOKUP_CONTACT");

/// The User-Agent for lookups: `Overtone/<version> ( <contact> )`, as
/// MusicBrainz asks. `contact` replaces [`DEFAULT_CONTACT`] when set.
pub fn user_agent(contact: Option<&str>) -> String {
    let base = format!("Overtone/{}", env!("CARGO_PKG_VERSION"));
    match contact
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .or(DEFAULT_CONTACT.map(str::trim).filter(|c| !c.is_empty()))
    {
        Some(contact) => format!("{base} ( {contact} )"),
        None => base,
    }
}

/// Percent-encodes a query parameter value.
pub(crate) fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(title: &str, artist: &str, secs: u64) -> Candidate {
        Candidate {
            provider: "test",
            provider_ref: title.into(),
            title: title.into(),
            artists: vec![artist.into()],
            duration_secs: Some(secs),
            disambiguation: None,
            fields: vec![
                (MetadataField::Label, "Hospital".into()),
                (MetadataField::Comment, "never".into()),
            ],
            provider_score: None,
            max_confidence: 1.0,
            preference: 0,
        }
    }

    #[test]
    fn picks_the_matching_candidate_and_never_suggests_comment() {
        let query = Query {
            title: "Hold On (Extended Mix)".into(),
            artist: "Mph".into(),
            duration_secs: Some(300),
        };
        let found = best_match(
            &query,
            vec![
                candidate("Hold On", "Someone Else", 300),
                candidate("Hold On", "MPH", 900),
                candidate("Hold On (Extended Mix)", "MPH", 305),
            ],
            matching::DEFAULT_STRICTNESS,
        )
        .expect("match");
        assert_eq!(found.candidate.duration_secs, Some(305));
        assert!((found.confidence - 1.0).abs() < f64::EPSILON);
        let suggestions = found.suggestions();
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].field, MetadataField::Label);
    }

    #[test]
    fn equal_matches_prefer_closer_durations_then_originals() {
        let query = Query {
            title: "Hold On".into(),
            artist: "Mph".into(),
            duration_secs: Some(300),
        };
        let mut compilation = candidate("Hold On", "MPH", 300);
        compilation.preference = 2;
        compilation.provider_ref = "compilation".into();
        let mut single_far = candidate("Hold On", "MPH", 320);
        single_far.provider_ref = "single-far".into();
        let mut single_near = candidate("Hold On", "MPH", 301);
        single_near.provider_ref = "single-near".into();
        let found = best_match(
            &query,
            vec![single_far, compilation, single_near],
            matching::DEFAULT_STRICTNESS,
        )
        .expect("match");
        assert_eq!(found.candidate.provider_ref, "single-near");
    }

    #[test]
    fn a_long_gap_loses_to_a_slightly_worse_title_at_the_right_length() {
        let query = Query {
            title: "Wicked and Dark".into(),
            artist: "MPH".into(),
            duration_secs: Some(300),
        };
        // An exact title 28 s off keeps 1 - 2/8 * 18/30 = 0.85 of its
        // confidence; a fuzzy title (about 0.94) at the exact length beats it.
        let far = candidate("Wicked and Dark", "MPH", 328);
        let near = candidate("Wicked and Darks", "MPH", 300);
        let ranked = ranked_matches(&query, vec![far, near], matching::DEFAULT_STRICTNESS);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].candidate.title, "Wicked and Darks");
        assert!((ranked[1].confidence - 0.85).abs() < 1e-9);
    }

    #[test]
    fn a_remix_never_takes_the_original_and_the_reverse() {
        let original = Query {
            title: "Hold On".into(),
            artist: "MPH".into(),
            duration_secs: Some(300),
        };
        let remix = Query {
            title: "Hold On (Skrillex Remix)".into(),
            ..original.clone()
        };
        let candidates = || {
            vec![
                candidate("Hold On (Skrillex Remix)", "MPH", 300),
                candidate("Hold On", "MPH", 300),
            ]
        };
        let strictness = matching::DEFAULT_STRICTNESS;
        let found = best_match(&original, candidates(), strictness).expect("original");
        assert_eq!(found.candidate.title, "Hold On");
        assert_eq!(ranked_matches(&original, candidates(), strictness).len(), 1);
        let found = best_match(&remix, candidates(), strictness).expect("remix");
        assert_eq!(found.candidate.title, "Hold On (Skrillex Remix)");
        assert_eq!(ranked_matches(&remix, candidates(), strictness).len(), 1);
    }

    #[test]
    fn user_agent_uses_the_given_contact_over_the_default() {
        assert!(user_agent(Some("dj@example.com")).ends_with("( dj@example.com )"));
        let default = user_agent(None);
        match DEFAULT_CONTACT {
            Some(contact) => assert!(default.contains(contact.trim())),
            None => assert!(!default.contains('(')),
        }
    }

    #[test]
    fn encodes_query_values() {
        assert_eq!(encode("a b&c/é"), "a%20b%26c%2F%C3%A9");
    }
}
