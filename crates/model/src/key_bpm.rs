//! A track's key and BPM, resolved from every place that records them.
//!
//! The file's standard tags (`TKEY`, `TBPM`, `INITIALKEY`, `tmpo`) come
//! first, then values other software left in the file (Mixed In Key's
//! data, Serato's analysis tags), then the DJ apps' own libraries. The
//! first source with a value wins. The others are kept, so a disagreement
//! can be shown instead of silently picked over.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{MusicalKey, TrackTags};

/// Where a key or BPM was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum KeyBpmSource {
    /// The file's standard key and BPM tags, or a `TXXX` frame of the
    /// same name.
    File,
    /// Mixed In Key's own data in the file.
    MixedInKey,
    /// Serato's analysis data, in the file or in Serato's library.
    Serato,
    /// Traktor's `collection.nml`.
    Traktor,
    /// Rekordbox's `master.db`.
    Rekordbox,
}

impl KeyBpmSource {
    pub const ALL: [Self; 5] = [
        Self::File,
        Self::MixedInKey,
        Self::Serato,
        Self::Traktor,
        Self::Rekordbox,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::MixedInKey => "mixed_in_key",
            Self::Serato => "serato",
            Self::Traktor => "traktor",
            Self::Rekordbox => "rekordbox",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|source| source.as_str() == value)
    }

    /// How the source is named to the DJ.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::File => "file tags",
            Self::MixedInKey => "Mixed In Key",
            Self::Serato => "Serato",
            Self::Traktor => "Traktor",
            Self::Rekordbox => "Rekordbox",
        }
    }
}

/// Key and BPM data found in a file beyond its standard tags. Either value
/// may come from a different source.
#[derive(Debug, Clone, PartialEq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct EmbeddedKeyBpm {
    pub bpm: Option<f64>,
    pub bpm_source: Option<KeyBpmSource>,
    pub key: Option<String>,
    pub key_source: Option<KeyBpmSource>,
}

/// One source's key and BPM for a track.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct KeyBpmReading {
    pub source: KeyBpmSource,
    pub bpm: Option<f64>,
    /// The key as the source spells it.
    pub key: Option<String>,
}

/// A key ready to show: Camelot when the text could be read as a key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct KeyDisplay {
    /// Camelot notation (`8A`). `None` when the text isn't a key Overtone
    /// can read; show `raw` then.
    pub camelot: Option<String>,
    /// Musical name, such as `Am`.
    pub name: Option<String>,
    /// Open Key notation, such as `1m`.
    pub open_key: Option<String>,
    /// The key as the source wrote it.
    pub raw: String,
    /// Sort order round the Camelot wheel (0 is `1A`, 23 is `12B`).
    pub rank: Option<u8>,
}

impl KeyDisplay {
    pub fn from_text(text: &str) -> Self {
        let parsed = MusicalKey::parse(text);
        Self {
            camelot: parsed.map(MusicalKey::camelot),
            name: parsed.map(|key| key.name().to_string()),
            open_key: parsed.map(MusicalKey::open_key),
            raw: text.trim().to_string(),
            rank: parsed.map(MusicalKey::wheel_rank),
        }
    }
}

/// The key and BPM Overtone shows for a track, and where they came from.
#[derive(Debug, Clone, PartialEq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct KeyBpm {
    pub bpm: Option<f64>,
    pub bpm_source: Option<KeyBpmSource>,
    pub key: Option<KeyDisplay>,
    pub key_source: Option<KeyBpmSource>,
    /// Another source has a BPM more than [`BPM_TOLERANCE`] away.
    pub bpm_disagrees: bool,
    /// Another source has a different key.
    pub key_disagrees: bool,
    /// Every source that had a value, in priority order.
    pub readings: Vec<KeyBpmReading>,
}

/// BPMs closer than this count as the same. DJ apps round differently
/// (`128`, `128.00`, `127.98`), and MP4 `tmpo` holds whole numbers, so a
/// 101.99 BPM track is tagged `101`.
pub const BPM_TOLERANCE: f64 = 1.0;

impl KeyBpm {
    /// Resolves key and BPM from the file's tags, other data in the file,
    /// and what DJ apps' libraries say (`imported`, any order).
    pub fn resolve(
        tags: &TrackTags,
        embedded: &EmbeddedKeyBpm,
        imported: &[KeyBpmReading],
    ) -> Self {
        let embedded_source = |source: Option<KeyBpmSource>| source.unwrap_or(KeyBpmSource::File);
        let mut readings = vec![
            KeyBpmReading {
                source: KeyBpmSource::File,
                bpm: tags.bpm,
                key: tags.key.clone(),
            },
            KeyBpmReading {
                source: embedded_source(embedded.bpm_source),
                bpm: embedded.bpm,
                key: None,
            },
            KeyBpmReading {
                source: embedded_source(embedded.key_source),
                bpm: None,
                key: embedded.key.clone(),
            },
        ];
        readings.extend_from_slice(imported);
        Self::from_readings(readings)
    }

    /// This resolution with more readings added, such as DJ app imports.
    pub fn with_readings(&self, more: &[KeyBpmReading]) -> Self {
        let mut readings = self.readings.clone();
        readings.extend_from_slice(more);
        Self::from_readings(readings)
    }

    /// Resolves from readings in any order. Readings from the same source
    /// merge, the earlier one's values first.
    pub fn from_readings(all: Vec<KeyBpmReading>) -> Self {
        let mut readings: Vec<KeyBpmReading> = Vec::new();
        for reading in all {
            let bpm = reading.bpm.filter(|b| b.is_finite() && *b > 0.0);
            let key = reading
                .key
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty());
            if bpm.is_none() && key.is_none() {
                continue;
            }
            match readings.iter_mut().find(|r| r.source == reading.source) {
                Some(found) => {
                    found.bpm = found.bpm.or(bpm);
                    if found.key.is_none() {
                        found.key = key;
                    }
                }
                None => readings.push(KeyBpmReading {
                    source: reading.source,
                    bpm,
                    key,
                }),
            }
        }
        readings.sort_by_key(|r| r.source);

        let bpm_reading = readings.iter().find(|r| r.bpm.is_some());
        let bpm = bpm_reading.and_then(|r| r.bpm);
        let bpm_disagrees = bpm.is_some_and(|chosen| {
            readings
                .iter()
                .filter_map(|r| r.bpm)
                .any(|other| (other - chosen).abs() > BPM_TOLERANCE)
        });

        // A key Overtone can read beats one it can't, whatever the order.
        let parsed = |r: &&KeyBpmReading| r.key.as_deref().and_then(MusicalKey::parse);
        let key_reading = readings
            .iter()
            .find(|r| parsed(r).is_some())
            .or_else(|| readings.iter().find(|r| r.key.is_some()));
        let chosen_key = key_reading.and_then(|r| parsed(&r));
        let key_disagrees = chosen_key.is_some_and(|chosen| {
            readings
                .iter()
                .filter_map(|r| r.key.as_deref().and_then(MusicalKey::parse))
                .any(|other| other != chosen)
        });

        Self {
            bpm,
            bpm_source: bpm_reading.map(|r| r.source),
            key: key_reading
                .and_then(|r| r.key.as_deref())
                .map(KeyDisplay::from_text),
            key_source: key_reading.map(|r| r.source),
            bpm_disagrees,
            key_disagrees,
            readings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(source: KeyBpmSource, bpm: Option<f64>, key: Option<&str>) -> KeyBpmReading {
        KeyBpmReading {
            source,
            bpm,
            key: key.map(str::to_string),
        }
    }

    #[test]
    fn file_tags_win_and_disagreements_are_flagged() {
        let tags = TrackTags {
            bpm: Some(174.0),
            key: Some("Fm".into()),
            ..TrackTags::default()
        };
        let resolved = KeyBpm::resolve(
            &tags,
            &EmbeddedKeyBpm::default(),
            &[
                reading(KeyBpmSource::Rekordbox, Some(87.0), Some("4A")),
                reading(KeyBpmSource::Serato, Some(174.0), Some("Fm")),
            ],
        );
        assert_eq!(resolved.bpm, Some(174.0));
        assert_eq!(resolved.bpm_source, Some(KeyBpmSource::File));
        assert!(resolved.bpm_disagrees);
        let key = resolved.key.expect("key");
        assert_eq!(key.camelot.as_deref(), Some("4A"));
        assert_eq!(key.name.as_deref(), Some("Fm"));
        assert!(!resolved.key_disagrees, "Fm and 4A are the same key");
        let sources: Vec<_> = resolved.readings.iter().map(|r| r.source).collect();
        assert_eq!(
            sources,
            [
                KeyBpmSource::File,
                KeyBpmSource::Serato,
                KeyBpmSource::Rekordbox
            ]
        );
    }

    #[test]
    fn falls_back_through_embedded_data_and_dj_apps() {
        let embedded = EmbeddedKeyBpm {
            bpm: Some(140.0),
            bpm_source: Some(KeyBpmSource::Serato),
            key: Some("3A".into()),
            key_source: Some(KeyBpmSource::MixedInKey),
        };
        let resolved = KeyBpm::resolve(&TrackTags::default(), &embedded, &[]);
        assert_eq!(resolved.bpm, Some(140.0));
        assert_eq!(resolved.bpm_source, Some(KeyBpmSource::Serato));
        assert_eq!(resolved.key_source, Some(KeyBpmSource::MixedInKey));

        let resolved = KeyBpm::resolve(
            &TrackTags::default(),
            &EmbeddedKeyBpm::default(),
            &[reading(KeyBpmSource::Traktor, Some(128.0), Some("1m"))],
        );
        assert_eq!(resolved.bpm_source, Some(KeyBpmSource::Traktor));
        assert_eq!(resolved.key.and_then(|k| k.camelot).as_deref(), Some("8A"));
    }

    #[test]
    fn a_readable_key_beats_unreadable_text() {
        let tags = TrackTags {
            key: Some("Energy 6".into()),
            ..TrackTags::default()
        };
        let resolved = KeyBpm::resolve(
            &tags,
            &EmbeddedKeyBpm::default(),
            &[reading(KeyBpmSource::Serato, None, Some("Am"))],
        );
        assert_eq!(resolved.key_source, Some(KeyBpmSource::Serato));

        let resolved = KeyBpm::resolve(&tags, &EmbeddedKeyBpm::default(), &[]);
        let key = resolved.key.expect("raw key kept");
        assert_eq!(key.camelot, None);
        assert_eq!(key.raw, "Energy 6");
    }

    #[test]
    fn empty_sources_leave_nothing() {
        let resolved = KeyBpm::resolve(
            &TrackTags::default(),
            &EmbeddedKeyBpm::default(),
            &[reading(KeyBpmSource::Serato, Some(0.0), Some(" "))],
        );
        assert_eq!(resolved, KeyBpm::default());
    }

    #[test]
    fn source_names_roundtrip() {
        for source in KeyBpmSource::ALL {
            assert_eq!(KeyBpmSource::parse(source.as_str()), Some(source));
        }
    }
}
