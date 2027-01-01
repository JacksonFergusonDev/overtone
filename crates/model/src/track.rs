use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{KeyBpm, QualityReport, UnixMillis, VibeId};

/// Stable database identifier for a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(transparent)]
pub struct TrackId(pub i64);

/// Audio codec family of a file, as decoded rather than as named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum AudioFormat {
    Flac,
    Wav,
    Aiff,
    /// Apple Lossless in an MP4 container.
    Alac,
    Mp3,
    /// AAC in an MP4 container.
    Aac,
    Opus,
    Vorbis,
    /// Anything else, including a format that a newer version of the app on the
    /// other side of a companion sync knows and this one doesn't.
    #[serde(other)]
    Other,
}

impl AudioFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Wav => "wav",
            Self::Aiff => "aiff",
            Self::Alac => "alac",
            Self::Mp3 => "mp3",
            Self::Aac => "aac",
            Self::Opus => "opus",
            Self::Vorbis => "vorbis",
            Self::Other => "other",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "flac" => Self::Flac,
            "wav" => Self::Wav,
            "aiff" => Self::Aiff,
            "alac" => Self::Alac,
            "mp3" => Self::Mp3,
            "aac" => Self::Aac,
            "opus" => Self::Opus,
            "vorbis" => Self::Vorbis,
            "other" => Self::Other,
            _ => return None,
        })
    }

    /// Whether the container claims lossless audio.
    pub fn is_lossless(self) -> bool {
        matches!(self, Self::Flac | Self::Wav | Self::Aiff | Self::Alac)
    }

    /// Guesses the format from a file extension, before decoding confirms it.
    /// `.m4a` returns `None` because it can hold either AAC or ALAC, and
    /// `.ogg`/`.oga` return `None` because Ogg can hold Vorbis, Opus, or FLAC.
    pub fn from_extension(extension: &str) -> Option<Self> {
        Some(match extension.to_ascii_lowercase().as_str() {
            "flac" => Self::Flac,
            "wav" | "wave" => Self::Wav,
            "aif" | "aiff" | "aifc" => Self::Aiff,
            "mp3" => Self::Mp3,
            "aac" => Self::Aac,
            "opus" => Self::Opus,
            _ => return None,
        })
    }
}

/// File extensions Overtone scans as audio. The app reads this list from
/// `app/src/bindings/audioExtensions.ts`, which a test below writes.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "wav", "wave", "aif", "aiff", "aifc", "mp3", "m4a", "aac", "alac", "mp4", "opus",
    "ogg", "oga",
];

/// Whether `extension` (without the dot, any case) is one Overtone scans.
pub fn is_audio_extension(extension: &str) -> bool {
    AUDIO_EXTENSIONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(extension))
}

/// Technical properties read from the file's stream headers.
#[derive(Debug, Clone, PartialEq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct AudioProperties {
    pub format: Option<AudioFormat>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub duration_ms: Option<u64>,
}

/// Embedded metadata read from the file's tags.
#[derive(Debug, Clone, PartialEq, Default, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct TrackTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub remixer: Option<String>,
    pub label: Option<String>,
    pub genre: Option<String>,
    pub year: Option<i32>,
    pub bpm: Option<f64>,
    /// Musical key as written in the tag (for example `8A` or `Am`).
    pub key: Option<String>,
    pub comment: Option<String>,
    pub grouping: Option<String>,
    /// The label's catalog number, such as `HOSP123`.
    #[serde(default)]
    pub catalog_number: Option<String>,
    #[serde(default)]
    pub isrc: Option<String>,
    /// Release date as written in the tag (`2021`, `2021-06`, or `2021-06-04`).
    #[serde(default)]
    pub release_date: Option<String>,
    /// Track number as written, such as `3` or `3/12`.
    #[serde(default)]
    pub track_number: Option<String>,
    /// Disc number as written, such as `1` or `1/2`.
    #[serde(default)]
    pub disc_number: Option<String>,
}

/// A track in the library: one immutable file on disk.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct Track {
    pub id: TrackId,
    /// Absolute path. Immutable after ingest; see `engineering/decisions/architecture-and-ui.md`.
    pub path: String,
    pub file_size: u64,
    pub modified_at: UnixMillis,
    /// Hash of the audio content only, so tag edits keep it stable.
    pub audio_hash: Option<String>,
    pub properties: AudioProperties,
    pub tags: TrackTags,
    /// The key and BPM to show, from the tags, other data in the file, and
    /// DJ apps' libraries.
    #[serde(default)]
    pub key_bpm: KeyBpm,
    pub vibes: Vec<VibeId>,
    pub quality: Option<QualityReport>,
    pub added_at: UnixMillis,
    /// Set when a rescan no longer finds the file. The record and its vibes are kept.
    pub missing_since: Option<UnixMillis>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_strings_roundtrip() {
        for format in [
            AudioFormat::Flac,
            AudioFormat::Wav,
            AudioFormat::Aiff,
            AudioFormat::Alac,
            AudioFormat::Mp3,
            AudioFormat::Aac,
            AudioFormat::Opus,
            AudioFormat::Vorbis,
            AudioFormat::Other,
        ] {
            assert_eq!(AudioFormat::parse(format.as_str()), Some(format));
        }
    }

    #[test]
    fn recognizes_audio_extensions_case_insensitively() {
        assert!(is_audio_extension("FLAC"));
        assert!(is_audio_extension("m4a"));
        assert!(is_audio_extension("OPUS"));
        assert!(is_audio_extension("ogg"));
        assert!(is_audio_extension("oga"));
        assert!(!is_audio_extension("jpg"));
        assert!(!is_audio_extension("nfo"));
        assert_eq!(AudioFormat::from_extension("AIF"), Some(AudioFormat::Aiff));
        assert_eq!(AudioFormat::from_extension("opus"), Some(AudioFormat::Opus));
        assert_eq!(AudioFormat::from_extension("m4a"), None);
        assert_eq!(AudioFormat::from_extension("ogg"), None);
    }

    /// ts-rs exports types only, so this writes the list itself, next to the
    /// bindings and under the same freshness check.
    #[test]
    fn exports_audio_extensions_to_typescript() {
        let dir = std::env::var_os("TS_RS_EXPORT_DIR").expect("set in .cargo/config.toml");
        let mut file = String::from(
            "// This file was generated from AUDIO_EXTENSIONS in crates/model/src/track.rs. Do not edit this file manually.\n\nexport const AUDIO_EXTENSIONS = [\n",
        );
        for extension in AUDIO_EXTENSIONS {
            file.push_str(&format!("  \"{extension}\",\n"));
        }
        file.push_str("];\n");
        std::fs::create_dir_all(&dir).expect("bindings folder");
        std::fs::write(std::path::Path::new(&dir).join("audioExtensions.ts"), file).expect("write");
    }

    #[test]
    fn track_id_serializes_as_number() {
        assert_eq!(
            serde_json::to_string(&TrackId(42)).expect("serialize"),
            "42"
        );
    }

    #[test]
    fn a_format_from_a_newer_version_reads_as_other() {
        let read = |json: &str| serde_json::from_str::<AudioFormat>(json).expect("format");
        assert_eq!(read(r#""musepack""#), AudioFormat::Other);
        assert_eq!(read(r#""opus""#), AudioFormat::Opus);
        assert_eq!(
            serde_json::to_string(&AudioFormat::Other).expect("json"),
            r#""other""#
        );
    }
}
