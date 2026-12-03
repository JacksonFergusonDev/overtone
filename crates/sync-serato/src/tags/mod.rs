//! A read-only parser for the cues, loops, and beatgrid Serato DJ stores
//! inside audio files.
//!
//! Serato keeps this data in three tags: `Serato Markers2` (hot cues, loops,
//! track color, BPM lock, Flip), `Serato Markers_` (a legacy fixed table of
//! 5 cues and 9 loops), and `Serato BeatGrid`. [`read_serato_tags`] finds
//! them in an MP3, FLAC, WAV, AIFF, or MP4 file and decodes each one
//! independently, so a damaged BeatGrid doesn't hide good cues.
//!
//! This module never writes. Editing Serato's tags is deferred (see
//! `engineering/decisions/dj-software-sync.md`); reading them lets Overtone
//! show what a DJ has set and prove that its own tag writes leave them alone.
//!
//! The format layouts follow Holzhaus/serato-tags (MIT) and were checked
//! against Mixxx's `src/track/serato/` parsers and the real files under
//! `local/music`; see `THIRD-PARTY-NOTICES.md`. Malformed data returns
//! [`TagError`]s and never panics.

use std::fmt;
use std::path::Path;

use serde::{Serialize, Serializer};

use crate::SeratoError;

mod b64;
mod beatgrid;
mod locate;
mod markers;
mod markers2;

pub use beatgrid::{BeatGrid, BeatMarker, TerminalMarker, parse_beatgrid};
pub use markers::{LegacyCue, LegacyLayout, LegacyLoop, LegacyMarkers, parse_legacy_markers};
pub use markers2::{Cue, Flip, Loop, Markers2, OtherEntry, parse_markers2};

/// The audio container a file's Serato tags were read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Container {
    Mp3,
    Flac,
    Wav,
    Aiff,
    Mp4,
}

/// An RGB color, shown and serialized as `#rrggbb`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Why one tag couldn't be decoded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TagError {
    pub tag: String,
    pub message: String,
}

impl TagError {
    pub(crate) fn new(tag: &str, message: impl Into<String>) -> Self {
        Self {
            tag: tag.to_string(),
            message: message.into(),
        }
    }
}

impl fmt::Display for TagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.tag, self.message)
    }
}

impl std::error::Error for TagError {}

pub(crate) fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// A NUL-terminated (or unterminated) UTF-8 string.
pub(crate) fn c_string(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// The Serato data found in one file. A tag that is absent is `None`; one
/// that is present but undecodable is `None` too, with its reason in
/// [`issues`](Self::issues).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeratoTags {
    pub container: Container,
    pub markers2: Option<Markers2>,
    pub legacy_markers: Option<LegacyMarkers>,
    pub beatgrid: Option<BeatGrid>,
    pub issues: Vec<TagError>,
}

impl SeratoTags {
    /// Whether the file carries any of the three tags, decodable or not.
    pub fn has_serato_data(&self) -> bool {
        self.markers2.is_some()
            || self.legacy_markers.is_some()
            || self.beatgrid.is_some()
            || !self.issues.is_empty()
    }

    /// The hot cues, preferring `Serato Markers2` (which has names) and
    /// falling back to the legacy table as Serato does for files that only
    /// have it.
    pub fn cue_count(&self) -> usize {
        match (&self.markers2, &self.legacy_markers) {
            (Some(m), _) if !m.cues.is_empty() => m.cues.len(),
            (_, Some(l)) => l.cues.len(),
            (Some(m), None) => m.cues.len(),
            _ => 0,
        }
    }

    /// The saved loops, chosen the same way as [`cue_count`](Self::cue_count).
    pub fn loop_count(&self) -> usize {
        match (&self.markers2, &self.legacy_markers) {
            (Some(m), _) if !m.loops.is_empty() => m.loops.len(),
            (_, Some(l)) => l.loops.len(),
            (Some(m), None) => m.loops.len(),
            _ => 0,
        }
    }
}

/// Reads and decodes Serato's tags from `path`, which is only opened for
/// reading. Fails only when the file can't be read or isn't a supported
/// container; per-tag problems are collected in [`SeratoTags::issues`].
pub fn read_serato_tags(path: &Path) -> Result<SeratoTags, SeratoError> {
    let (container, raw) = locate::read_raw(path)?;
    let mut tags = SeratoTags {
        container,
        markers2: None,
        legacy_markers: None,
        beatgrid: None,
        issues: Vec::new(),
    };
    let legacy_layout = if container == Container::Mp4 {
        LegacyLayout::Mp4
    } else {
        LegacyLayout::Id3
    };
    decode(
        raw.markers2,
        parse_markers2,
        &mut tags.markers2,
        &mut tags.issues,
    );
    decode(
        raw.markers,
        |data| parse_legacy_markers(data, legacy_layout),
        &mut tags.legacy_markers,
        &mut tags.issues,
    );
    decode(
        raw.beatgrid,
        parse_beatgrid,
        &mut tags.beatgrid,
        &mut tags.issues,
    );
    Ok(tags)
}

fn decode<T>(
    raw: Option<Result<Vec<u8>, TagError>>,
    parse: impl FnOnce(&[u8]) -> Result<T, TagError>,
    slot: &mut Option<T>,
    issues: &mut Vec<TagError>,
) {
    match raw.map(|r| r.and_then(|data| parse(&data))) {
        Some(Ok(value)) => *slot = Some(value),
        Some(Err(error)) => issues.push(error),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::locate::tests::{frame, geob, id3_tag, wrapped};
    use crate::tags::{
        beatgrid::fixtures as bg, markers::fixtures as mk, markers2::fixtures as m2,
    };

    fn markers2_data() -> Vec<u8> {
        m2::tag(
            &[
                m2::entry("COLOR", &[0, 1, 2, 3]),
                m2::entry("CUE", &m2::cue_body(0, 1000, [255, 0, 0], "A")),
                m2::entry(
                    "LOOP",
                    &m2::loop_body(1, 2000, 3000, [0, 255, 0], false, ""),
                ),
            ],
            false,
            Some(72),
            470,
        )
    }

    fn write_mp3(dir: &Path, name: &str, frames: &[Vec<u8>]) -> std::path::PathBuf {
        let mut bytes = id3_tag(4, 0, frames, 64);
        bytes.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        bytes.extend_from_slice(&[0; 400]);
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn reads_all_three_tags_from_an_mp3() {
        let dir = tempfile::tempdir().unwrap();
        let entries = (0..14)
            .map(|i| {
                if i == 0 {
                    mk::id3_entry(1, Some(1000), None, 0xff_0000, false)
                } else {
                    mk::empty_slot()
                }
            })
            .collect::<Vec<_>>();
        let path = write_mp3(
            dir.path(),
            "a.mp3",
            &[
                frame(4, "GEOB", 0, &geob("Serato Markers2", &markers2_data(), 0)),
                frame(
                    4,
                    "GEOB",
                    0,
                    &geob("Serato Markers_", &mk::id3_tag(&entries, 0x01_0203), 0),
                ),
                frame(
                    4,
                    "GEOB",
                    0,
                    &geob(
                        "Serato BeatGrid",
                        &bg::tag(&[], Some((0.25, 128.0)), &[0x37]),
                        0,
                    ),
                ),
            ],
        );
        let tags = read_serato_tags(&path).unwrap();
        assert_eq!(tags.container, Container::Mp3);
        assert!(tags.issues.is_empty(), "{:?}", tags.issues);
        assert_eq!(tags.markers2.as_ref().unwrap().cues[0].name, "A");
        assert_eq!(tags.legacy_markers.as_ref().unwrap().cues.len(), 1);
        assert_eq!(tags.beatgrid.as_ref().unwrap().first_bpm(), Some(128.0));
        assert_eq!((tags.cue_count(), tags.loop_count()), (1, 1));
        assert!(tags.has_serato_data());
    }

    #[test]
    fn reads_flac_vorbis_comments() {
        let mut vorbis = Vec::new();
        vorbis.extend_from_slice(&1u32.to_le_bytes());
        vorbis.push(b'v');
        vorbis.extend_from_slice(&2u32.to_le_bytes());
        for (key, value) in [
            (
                "SERATO_MARKERS_V2",
                wrapped("Serato Markers2", &markers2_data(), Some(72)),
            ),
            (
                "SERATO_BEATGRID",
                wrapped(
                    "Serato BeatGrid",
                    &bg::tag(&[], Some((0.25, 128.0)), &[]),
                    None,
                ),
            ),
        ] {
            let mut entry = format!("{key}=").into_bytes();
            entry.extend_from_slice(&value);
            vorbis.extend_from_slice(&u32::try_from(entry.len()).unwrap().to_le_bytes());
            vorbis.extend_from_slice(&entry);
        }
        let mut file = b"fLaC".to_vec();
        file.extend_from_slice(&[0, 0, 0, 34]);
        file.extend_from_slice(&[0; 34]);
        let len = u32::try_from(vorbis.len()).unwrap().to_be_bytes();
        file.extend_from_slice(&[0x84, len[1], len[2], len[3]]);
        file.extend_from_slice(&vorbis);
        file.extend_from_slice(&[0xff, 0xf8, 0, 0]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.flac");
        std::fs::write(&path, file).unwrap();
        let tags = read_serato_tags(&path).unwrap();
        assert_eq!(tags.container, Container::Flac);
        assert!(tags.issues.is_empty(), "{:?}", tags.issues);
        assert_eq!(tags.markers2.unwrap().loops.len(), 1);
        assert_eq!(tags.beatgrid.unwrap().footer, None);
    }

    #[test]
    fn reads_the_id3_chunk_of_wav_and_aiff() {
        let tag = id3_tag(
            3,
            0,
            &[frame(
                3,
                "GEOB",
                0,
                &geob("Serato Markers2", &markers2_data(), 0),
            )],
            0,
        );
        let dir = tempfile::tempdir().unwrap();
        // WAV: little-endian sizes, chunk padded to even length.
        let mut wav = b"RIFF\0\0\0\0WAVEdata".to_vec();
        wav.extend_from_slice(&3u32.to_le_bytes());
        wav.extend_from_slice(&[1, 2, 3, 0]);
        wav.extend_from_slice(b"ID3 ");
        wav.extend_from_slice(&u32::try_from(tag.len()).unwrap().to_le_bytes());
        wav.extend_from_slice(&tag);
        let path = dir.path().join("a.wav");
        std::fs::write(&path, &wav).unwrap();
        let tags = read_serato_tags(&path).unwrap();
        assert_eq!(tags.container, Container::Wav);
        assert_eq!(tags.markers2.unwrap().cues.len(), 1);
        // AIFF: big-endian sizes.
        let mut aiff = b"FORM\0\0\0\0AIFFSSND".to_vec();
        aiff.extend_from_slice(&4u32.to_be_bytes());
        aiff.extend_from_slice(&[0; 4]);
        aiff.extend_from_slice(b"ID3 ");
        aiff.extend_from_slice(&u32::try_from(tag.len()).unwrap().to_be_bytes());
        aiff.extend_from_slice(&tag);
        let path = dir.path().join("a.aif");
        std::fs::write(&path, &aiff).unwrap();
        let tags = read_serato_tags(&path).unwrap();
        assert_eq!(tags.container, Container::Aiff);
        assert_eq!(tags.markers2.unwrap().cues.len(), 1);
    }

    #[test]
    fn a_bad_tag_is_reported_without_hiding_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_mp3(
            dir.path(),
            "a.mp3",
            &[
                frame(4, "GEOB", 0, &geob("Serato Markers2", &markers2_data(), 0)),
                frame(
                    4,
                    "GEOB",
                    0,
                    &geob("Serato BeatGrid", &[1, 0, 0, 0, 0, 9, 1], 0),
                ),
            ],
        );
        let tags = read_serato_tags(&path).unwrap();
        assert!(tags.markers2.is_some());
        assert!(tags.beatgrid.is_none());
        assert_eq!(tags.issues.len(), 1);
        assert_eq!(tags.issues[0].tag, "Serato BeatGrid");
    }

    #[test]
    fn files_without_serato_data_and_unsupported_files() {
        let dir = tempfile::tempdir().unwrap();
        let plain = write_mp3(dir.path(), "plain.mp3", &[frame(4, "TIT2", 0, b"\0x")]);
        let tags = read_serato_tags(&plain).unwrap();
        assert!(!tags.has_serato_data());
        let junk = dir.path().join("junk.bin");
        std::fs::write(&junk, b"not audio at all").unwrap();
        assert!(read_serato_tags(&junk).is_err());
        let empty = dir.path().join("empty.mp3");
        std::fs::write(&empty, b"").unwrap();
        assert!(read_serato_tags(&empty).is_err());
        assert!(read_serato_tags(&dir.path().join("missing.mp3")).is_err());
    }

    #[test]
    fn truncating_a_real_looking_file_anywhere_never_panics() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_mp3(
            dir.path(),
            "a.mp3",
            &[frame(
                4,
                "GEOB",
                0,
                &geob("Serato Markers2", &markers2_data(), 0),
            )],
        );
        let bytes = std::fs::read(&path).unwrap();
        let cut_path = dir.path().join("cut.mp3");
        for cut in (0..bytes.len()).step_by(7) {
            std::fs::write(&cut_path, &bytes[..cut]).unwrap();
            let _ = read_serato_tags(&cut_path);
        }
    }
}
