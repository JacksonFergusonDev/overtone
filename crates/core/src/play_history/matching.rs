//! Which library track a past load was.
//!
//! Half of a long history points at files that have since moved, so the path
//! alone finds too few. Each step takes only a single candidate, and every
//! step after the path also needs the title, BPM or key to agree: a file name
//! can be reused for other music. Measured in
//! `engineering/decisions/play-history.md`.

use std::collections::HashMap;

use overtone_library::NewEntry;
use overtone_model::{MusicalKey, Track};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

/// How an entry was matched to a library track, or why it wasn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum MatchMethod {
    Path,
    FileName,
    /// The same name with another extension.
    Stem,
    ArtistTitle,
    /// Several tracks fit equally well.
    Ambiguous,
    /// No track fits.
    None,
    /// Streamed, so there is no file to find.
    Streaming,
}

impl MatchMethod {
    pub const ALL: [Self; 7] = [
        Self::Path,
        Self::FileName,
        Self::Stem,
        Self::ArtistTitle,
        Self::Ambiguous,
        Self::None,
        Self::Streaming,
    ];

    pub fn matched(self) -> bool {
        matches!(
            self,
            Self::Path | Self::FileName | Self::Stem | Self::ArtistTitle
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::FileName => "file_name",
            Self::Stem => "stem",
            Self::ArtistTitle => "artist_title",
            Self::Ambiguous => "ambiguous",
            Self::None => "none",
            Self::Streaming => "streaming",
        }
    }
}

/// Lowercase, NFC and single spaces, so spellings of one name compare equal.
pub(super) fn fold(text: &str) -> String {
    let text: String = text.nfc().flat_map(char::to_lowercase).collect();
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
    path.trim_start_matches('/').nfc().collect()
}

fn name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn stem_of(name: &str) -> &str {
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| if stem.is_empty() { name } else { stem })
}

/// Indexes into the track list. Files that are there and files that are
/// missing are kept apart, so a moved file's new record wins over its old.
#[derive(Default)]
struct Index {
    path: HashMap<String, usize>,
    name: HashMap<String, Vec<usize>>,
    stem: HashMap<String, Vec<usize>>,
    artist_title: HashMap<(String, String), Vec<usize>>,
}

pub(super) struct Matcher<'a> {
    tracks: &'a [Track],
    present: Index,
    missing: Index,
}

impl<'a> Matcher<'a> {
    pub fn new(tracks: &'a [Track]) -> Self {
        let (mut present, mut missing) = (Index::default(), Index::default());
        for (at, track) in tracks.iter().enumerate() {
            let index = if track.missing_since.is_none() {
                &mut present
            } else {
                &mut missing
            };
            index.path.insert(path_key(&track.path), at);
            let name = fold(name_of(&track.path));
            index
                .stem
                .entry(stem_of(&name).to_owned())
                .or_default()
                .push(at);
            index.name.entry(name).or_default().push(at);
            if let (Some(artist), Some(title)) = (&track.tags.artist, &track.tags.title) {
                index
                    .artist_title
                    .entry((fold(artist), fold(title)))
                    .or_default()
                    .push(at);
            }
        }
        Self {
            tracks,
            present,
            missing,
        }
    }

    /// The index of the track, and how it was found.
    pub fn find(&self, entry: &NewEntry) -> (Option<usize>, MatchMethod) {
        if entry.stream_uri.is_some() {
            return (None, MatchMethod::Streaming);
        }
        let mut ambiguous = false;
        for index in [&self.present, &self.missing] {
            let (found, method) = self.find_in(index, entry);
            if found.is_some() {
                return (found, method);
            }
            ambiguous |= method == MatchMethod::Ambiguous;
        }
        let method = if ambiguous {
            MatchMethod::Ambiguous
        } else {
            MatchMethod::None
        };
        (None, method)
    }

    fn find_in(&self, index: &Index, entry: &NewEntry) -> (Option<usize>, MatchMethod) {
        if let Some(at) = entry
            .path
            .as_deref()
            .and_then(|path| index.path.get(&path_key(path)))
        {
            return (Some(*at), MatchMethod::Path);
        }
        let name = entry.file_name.as_deref().map(fold);
        let steps = [
            (
                name.as_ref().and_then(|name| index.name.get(name)),
                MatchMethod::FileName,
            ),
            (
                name.as_deref()
                    .and_then(|name| index.stem.get(stem_of(name))),
                MatchMethod::Stem,
            ),
            (
                entry
                    .artist
                    .as_deref()
                    .zip(entry.title.as_deref())
                    .and_then(|(a, t)| index.artist_title.get(&(fold(a), fold(t)))),
                MatchMethod::ArtistTitle,
            ),
        ];
        for (candidates, method) in steps {
            let agreeing: Vec<usize> = candidates
                .into_iter()
                .flatten()
                .copied()
                .filter(|at| self.agrees(*at, entry, method))
                .collect();
            match agreeing.as_slice() {
                [] => {}
                [one] => return (Some(*one), method),
                several => {
                    // Only entries Serato DJ 4 recorded itself have a size.
                    let mut same_size = several.iter().filter(|at| {
                        i64::try_from(self.tracks[**at].file_size).ok() == entry.file_size
                    });
                    return match (same_size.next(), same_size.next()) {
                        (Some(one), None) => (Some(*one), method),
                        _ => (None, MatchMethod::Ambiguous),
                    };
                }
            }
        }
        (None, MatchMethod::None)
    }

    fn agrees(&self, at: usize, entry: &NewEntry, method: MatchMethod) -> bool {
        let track = &self.tracks[at];
        let title = entry
            .title
            .as_deref()
            .zip(track.tags.title.as_deref())
            .is_some_and(|(a, b)| fold(a) == fold(b));
        let bpm = entry
            .bpm
            .zip(track.key_bpm.bpm)
            .is_some_and(|(a, b)| bpm_agrees(a, b));
        let key = entry
            .key
            .as_deref()
            .and_then(MusicalKey::parse)
            .zip(
                track
                    .key_bpm
                    .key
                    .as_ref()
                    .and_then(|k| MusicalKey::parse(&k.raw)),
            )
            .is_some_and(|(a, b)| a == b);
        match method {
            // The title is already part of this one.
            MatchMethod::ArtistTitle => bpm || key,
            _ => title || bpm || key,
        }
    }
}
