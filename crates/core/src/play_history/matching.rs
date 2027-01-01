//! Match Serato's recorded file identity against the current library.

use std::collections::HashMap;

use overtone_library::{NewEntry, StoredEntry};
use overtone_model::{MusicalKey, Track, TrackId, is_audio_extension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

/// How an entry was matched to a library track, or why it wasn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum MatchMethod {
    Path,
    Relocated,
    FileName,
    Stem,
    ArtistTitle,
    Normalized,
    Manual,
    Ambiguous,
    InsufficientEvidence,
    Rejected,
    None,
    Streaming,
}

impl MatchMethod {
    pub const ALL: [Self; 12] = [
        Self::Path,
        Self::Relocated,
        Self::FileName,
        Self::Stem,
        Self::ArtistTitle,
        Self::Normalized,
        Self::Manual,
        Self::Ambiguous,
        Self::InsufficientEvidence,
        Self::Rejected,
        Self::None,
        Self::Streaming,
    ];

    pub fn matched(self) -> bool {
        matches!(
            self,
            Self::Path
                | Self::Relocated
                | Self::FileName
                | Self::Stem
                | Self::ArtistTitle
                | Self::Normalized
                | Self::Manual
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::Relocated => "relocated",
            Self::FileName => "file_name",
            Self::Stem => "stem",
            Self::ArtistTitle => "artist_title",
            Self::Normalized => "normalized",
            Self::Manual => "manual",
            Self::Ambiguous => "ambiguous",
            Self::InsufficientEvidence => "insufficient_evidence",
            Self::Rejected => "rejected",
            Self::None => "none",
            Self::Streaming => "streaming",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum MatchConfidence {
    Strong,
    Possible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum MatchEvidence {
    Title,
    Artist,
    Duration,
    FileSize,
    Bpm,
    Key,
    ArtistConflict,
    TitleConflict,
    DurationConflict,
    VersionConflict,
}

/// Lowercase, NFC and single spaces, so spellings of one name compare equal.
pub(super) fn fold(text: &str) -> String {
    if text.is_ascii() {
        let mut out = String::with_capacity(text.len());
        for word in text.split_whitespace() {
            if !out.is_empty() {
                out.push(' ');
            }
            for byte in word.bytes() {
                out.push(byte.to_ascii_lowercase() as char);
            }
        }
        return out;
    }
    let text: String = text.nfc().flat_map(char::to_lowercase).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Treat punctuation and separators as word boundaries. Keep diacritics and
/// every word, including version information like "live", "edit" and "remix".
fn words(text: &str) -> String {
    if text.is_ascii() {
        let mut out = String::with_capacity(text.len());
        let mut in_word = false;
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() {
                if !in_word && !out.is_empty() {
                    out.push(' ');
                }
                out.push(byte.to_ascii_lowercase() as char);
                in_word = true;
            } else {
                in_word = false;
            }
        }
        return out;
    }
    let text: String = text
        .nfc()
        .flat_map(char::to_lowercase)
        .map(|ch| {
            if ch.is_alphanumeric() || unicode_normalization::char::is_combining_mark(ch) {
                ch
            } else {
                ' '
            }
        })
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Log2 ratio of two tempos with doubles and halves folded together, from
/// -0.5 to 0.5.
pub(super) fn bpm_step(from: f64, to: f64) -> f64 {
    let step = (to / from).log2();
    step - step.round()
}

fn bpm_agrees(a: f64, b: f64) -> bool {
    // Older entries hold whole numbers.
    (bpm_step(a, b).exp2() - 1.0).abs() * a.min(b) <= 1.0
}

fn path_key(path: &str) -> String {
    if path.is_ascii() {
        let trimmed = path.trim_start_matches(['/', '\\']);
        if !trimmed.contains('\\') {
            return trimmed.to_owned();
        }
        return trimmed.replace('\\', "/");
    }
    path.replace('\\', "/")
        .trim_start_matches('/')
        .nfc()
        .collect()
}

fn name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn entry_name(entry: &NewEntry) -> Option<&str> {
    entry
        .file_name
        .as_deref()
        .or_else(|| entry.path.as_deref().map(name_of))
}

fn stem_of(name: &str) -> &str {
    name.rsplit_once('.')
        .filter(|(stem, extension)| !stem.is_empty() && is_audio_extension(extension))
        .map_or(name, |(stem, _)| stem)
}

fn edition(s: Option<&str>) -> Option<String> {
    s.map(words).filter(|text| !text.is_empty())
}

/// A filename can carry version information absent from its tags. Keep the
/// words after the title when possible, including a remixer's name.
fn version_hint(stem: &str, title: Option<&str>) -> Option<String> {
    let stem = words(stem);
    let suffix = title
        .map(words)
        .filter(|title| !title.is_empty())
        .and_then(|title| {
            let haystack = format!(" {stem} ");
            let needle = format!(" {title} ");
            haystack
                .split_once(&needle)
                .map(|(_, suffix)| suffix.trim().to_owned())
        });
    let version = suffix.as_deref().unwrap_or(&stem);
    version
        .split_whitespace()
        .any(|word| {
            matches!(
                word,
                "edit"
                    | "mix"
                    | "remix"
                    | "rework"
                    | "version"
                    | "extended"
                    | "instrumental"
                    | "acapella"
                    | "bootleg"
                    | "vip"
                    | "dub"
                    | "live"
            )
        })
        .then(|| version.to_owned())
}

fn agrees_on_suffix(a: &str, b: &str) -> bool {
    a.rsplit(['/', '\\'])
        .zip(b.rsplit(['/', '\\']))
        .take_while(|(a, b)| !a.is_empty() && fold(a) == fold(b))
        .take(3)
        .count()
        == 3
}

#[derive(Default)]
struct Index {
    path: HashMap<String, Vec<usize>>,
    stem: HashMap<String, Vec<usize>>,
    artist_title: HashMap<(String, String), Vec<usize>>,
}

struct TrackMeta {
    path_key: String,
    folded_name: String,
    folded_title: Option<String>,
    folded_artist: Option<String>,
    edition_title: Option<String>,
    edition_artist: Option<String>,
    parsed_key: Option<MusicalKey>,
}

struct EntryMeta {
    path: Option<String>,
    folded_name: Option<String>,
    folded_title: Option<String>,
    folded_artist: Option<String>,
    edition_title: Option<String>,
    edition_artist: Option<String>,
    parsed_key: Option<MusicalKey>,
}

pub(super) struct Matcher<'a> {
    tracks: &'a [Track],
    meta: Vec<TrackMeta>,
    by_id: HashMap<TrackId, usize>,
    index: Index,
}

#[derive(Debug)]
pub(super) struct Candidate {
    pub at: usize,
    pub method: MatchMethod,
    pub strong: bool,
    pub evidence: Vec<MatchEvidence>,
}

impl Candidate {
    pub fn confidence(&self) -> MatchConfidence {
        if self.strong {
            MatchConfidence::Strong
        } else {
            MatchConfidence::Possible
        }
    }
}

impl<'a> Matcher<'a> {
    pub fn new(tracks: &'a [Track]) -> Self {
        let mut index = Index::default();
        let mut by_id = HashMap::with_capacity(tracks.len());
        let mut meta = Vec::with_capacity(tracks.len());
        for (at, track) in tracks.iter().enumerate() {
            by_id.insert(track.id, at);
            let pkey = path_key(&track.path);
            index.path.entry(pkey.clone()).or_default().push(at);
            let name = name_of(&track.path);
            let stem = words(stem_of(name));
            if !stem.is_empty() {
                index.stem.entry(stem).or_default().push(at);
            }
            let edition_artist = edition(track.tags.artist.as_deref());
            let edition_title = edition(track.tags.title.as_deref());
            if let (Some(artist), Some(title)) = (&edition_artist, &edition_title) {
                index
                    .artist_title
                    .entry((artist.clone(), title.clone()))
                    .or_default()
                    .push(at);
            }
            meta.push(TrackMeta {
                path_key: pkey,
                folded_name: fold(name),
                folded_title: track.tags.title.as_deref().map(fold),
                folded_artist: track.tags.artist.as_deref().map(fold),
                edition_title,
                edition_artist,
                parsed_key: track
                    .key_bpm
                    .key
                    .as_ref()
                    .and_then(|key| MusicalKey::parse(&key.raw)),
            });
        }
        Self {
            tracks,
            meta,
            by_id,
            index,
        }
    }

    pub fn candidates(&self, entry: &NewEntry) -> Vec<Candidate> {
        if entry.stream_uri.is_some() {
            return Vec::new();
        }
        let path = entry.path.as_deref().map(path_key);
        let exact = path.as_ref().and_then(|path| self.index.path.get(path));
        let stem = entry_name(entry).map(|name| words(stem_of(name)));
        let from_stem = stem.as_ref().and_then(|stem| self.index.stem.get(stem));
        let edition_artist = edition(entry.artist.as_deref());
        let edition_title = edition(entry.title.as_deref());
        let from_tags = edition_artist
            .as_ref()
            .zip(edition_title.as_ref())
            .and_then(|(artist, title)| {
                self.index
                    .artist_title
                    .get(&(artist.clone(), title.clone()))
            });
        let mut found: Vec<_> = [exact, from_stem, from_tags]
            .into_iter()
            .flatten()
            .flatten()
            .copied()
            .collect();
        if found.is_empty() {
            return Vec::new();
        }
        found.sort_unstable();
        found.dedup();
        let entry_meta = EntryMeta {
            path,
            folded_name: entry_name(entry).map(fold),
            folded_title: entry.title.as_deref().map(fold),
            folded_artist: entry.artist.as_deref().map(fold),
            edition_title,
            edition_artist,
            parsed_key: entry.key.as_deref().and_then(MusicalKey::parse),
        };
        let mut candidates: Vec<_> = found
            .into_iter()
            .map(|at| self.candidate(at, entry, &entry_meta))
            .collect();
        candidates.sort_by_key(|candidate| {
            let track = &self.tracks[candidate.at];
            (
                track.missing_since.is_some(),
                !candidate.strong,
                candidate.method,
                std::cmp::Reverse(
                    candidate
                        .evidence
                        .iter()
                        .filter(|evidence| {
                            !matches!(
                                evidence,
                                MatchEvidence::ArtistConflict
                                    | MatchEvidence::TitleConflict
                                    | MatchEvidence::DurationConflict
                                    | MatchEvidence::VersionConflict
                            )
                        })
                        .count(),
                ),
                track.id,
            )
        });
        candidates
    }

    fn candidate(&self, at: usize, entry: &NewEntry, entry_meta: &EntryMeta) -> Candidate {
        let track = &self.tracks[at];
        let track_meta = &self.meta[at];
        let path = entry_meta.path.as_deref();
        let name = entry_meta.folded_name.as_deref();
        let target_name = track_meta.folded_name.as_str();
        let same_name = name == Some(target_name);
        let same_stem = name.is_some_and(|name| stem_of(name) == stem_of(target_name));
        let same_format = name
            .zip(target_name.rsplit_once('.'))
            .is_some_and(|(name, (_, ext))| {
                name.rsplit_once('.')
                    .is_some_and(|(_, source_ext)| source_ext == ext)
            });
        let changed_format = name.is_some_and(|name| {
            !same_format && stem_of(name) != name && stem_of(target_name) != target_name
        });
        let title = entry_meta
            .edition_title
            .as_deref()
            .zip(track_meta.edition_title.as_deref());
        let artist = entry_meta
            .edition_artist
            .as_deref()
            .zip(track_meta.edition_artist.as_deref());
        let duration = entry
            .duration_ms
            .and_then(|ms| u64::try_from(ms).ok())
            .zip(track.properties.duration_ms)
            .filter(|(a, b)| *a > 0 && *b > 0);
        let title_agrees = title.is_some_and(|(a, b)| a == b);
        let artist_agrees = artist.is_some_and(|(a, b)| a == b);
        let duration_agrees = duration.is_some_and(|(a, b)| a.abs_diff(b) <= 2_000);
        let title_conflict = title.is_some_and(|(a, b)| a != b);
        let artist_conflict = artist.is_some_and(|(a, b)| a != b);
        let duration_conflict = duration.is_some() && !duration_agrees;
        let size = same_format
            && entry
                .file_size
                .is_some_and(|size| size > 0 && u64::try_from(size).ok() == Some(track.file_size));
        let bpm = entry
            .bpm
            .zip(track.key_bpm.bpm)
            .is_some_and(|(a, b)| bpm_agrees(a, b));
        let key = entry_meta
            .parsed_key
            .zip(track_meta.parsed_key)
            .is_some_and(|(a, b)| a == b);
        let exact_tags = title_agrees
            && artist_agrees
            && entry_meta.folded_title == track_meta.folded_title
            && entry_meta.folded_artist == track_meta.folded_artist;
        let metadata = title_agrees && artist_agrees;
        let corroboration = duration_agrees || size || bpm || key;
        let version_conflict = !same_stem
            && name.is_some_and(|name| {
                version_hint(stem_of(name), entry.title.as_deref())
                    != version_hint(stem_of(target_name), track.tags.title.as_deref())
            });

        let (method, strong) = if path.is_some_and(|path| path == track_meta.path_key) {
            (MatchMethod::Path, true)
        } else if same_name && path.is_some_and(|path| agrees_on_suffix(path, &track.path)) {
            (
                MatchMethod::Relocated,
                title_agrees || duration_agrees || size,
            )
        } else if same_name {
            (
                MatchMethod::FileName,
                title_agrees || size || (duration_agrees && (artist_agrees || bpm || key)),
            )
        } else if changed_format && same_stem {
            (
                MatchMethod::Stem,
                metadata && corroboration || title_agrees && duration_agrees,
            )
        } else if exact_tags {
            (MatchMethod::ArtistTitle, corroboration)
        } else {
            (
                MatchMethod::Normalized,
                metadata && (duration_agrees || size || (bpm && key)),
            )
        };
        let evidence = [
            (title_agrees, MatchEvidence::Title),
            (artist_agrees, MatchEvidence::Artist),
            (duration_agrees, MatchEvidence::Duration),
            (size, MatchEvidence::FileSize),
            (bpm, MatchEvidence::Bpm),
            (key, MatchEvidence::Key),
            (title_conflict, MatchEvidence::TitleConflict),
            (artist_conflict, MatchEvidence::ArtistConflict),
            (duration_conflict, MatchEvidence::DurationConflict),
            (version_conflict, MatchEvidence::VersionConflict),
        ]
        .into_iter()
        .filter_map(|(given, evidence)| given.then_some(evidence))
        .collect();
        Candidate {
            at,
            method,
            strong: strong
                && !duration_conflict
                && !artist_conflict
                && !title_conflict
                && !version_conflict,
            evidence,
        }
    }

    pub fn find(
        &self,
        stored: &StoredEntry,
        decisions: Option<&HashMap<TrackId, bool>>,
        candidates: &[Candidate],
    ) -> (Option<usize>, MatchMethod) {
        if stored.entry.stream_uri.is_some() {
            return (None, MatchMethod::Streaming);
        }
        if let Some(at) = decisions
            .into_iter()
            .flatten()
            .find_map(|(id, accepted)| accepted.then(|| self.by_id.get(id)).flatten().copied())
        {
            return (Some(at), MatchMethod::Manual);
        }
        let Some(first) = candidates.iter().find(|candidate| candidate.strong) else {
            return (
                None,
                if candidates.is_empty() {
                    MatchMethod::None
                } else {
                    MatchMethod::InsufficientEvidence
                },
            );
        };
        let present = self.tracks[first.at].missing_since.is_none();
        let mut top = candidates.iter().filter(|candidate| {
            candidate.strong
                && candidate.method == first.method
                && self.tracks[candidate.at].missing_since.is_none() == present
        });
        let first = top
            .next()
            .expect("first strong candidate belongs to its own tier");
        let chosen = if let Some(second) = top.next() {
            let mut sized = [first, second]
                .into_iter()
                .chain(top)
                .filter(|candidate| candidate.evidence.contains(&MatchEvidence::FileSize));
            match (sized.next(), sized.next()) {
                (Some(only), None) => only,
                _ => return (None, MatchMethod::Ambiguous),
            }
        } else {
            first
        };
        if decisions.and_then(|d| d.get(&self.tracks[chosen.at].id)) == Some(&false) {
            return (None, MatchMethod::Rejected);
        }
        (Some(chosen.at), chosen.method)
    }
}
