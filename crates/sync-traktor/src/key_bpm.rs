//! Read-only access to the key and BPM in `collection.nml`.
//!
//! Each `COLLECTION/ENTRY` holds a `LOCATION`, `TEMPO/@BPM` (such as
//! `128.000046`), `INFO/@KEY` (the key in the notation Traktor shows,
//! Open Key `8m` by default), and `MUSICAL_KEY/@VALUE`, 0 to 23 (C to B
//! major, then C to B minor). The `MUSICAL_KEY` mapping follows the format
//! survey and is unverified against a real install, see
//! `engineering/manual-verification.md`. `INFO/@KEY` is preferred when it
//! reads as a key.

use std::path::PathBuf;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::{TraktorError, path_from_key, scan};

/// One collection entry's key and BPM.
#[derive(Debug, Clone, PartialEq)]
pub struct TraktorKeyBpm {
    /// Absolute path of the file.
    pub path: PathBuf,
    pub bpm: Option<f64>,
    /// `INFO/@KEY` as written, such as `8m`.
    pub key_text: Option<String>,
    /// `MUSICAL_KEY/@VALUE`, 0 to 23.
    pub musical_key: Option<i64>,
}

#[derive(Default)]
struct Entry {
    volume: Option<String>,
    dir: Option<String>,
    file: Option<String>,
    bpm: Option<f64>,
    key_text: Option<String>,
    musical_key: Option<i64>,
}

fn malformed(err: impl std::fmt::Display) -> TraktorError {
    TraktorError::Malformed(err.to_string())
}

fn attr(e: &BytesStart<'_>, name: &[u8]) -> Result<Option<String>, TraktorError> {
    for attr in e.attributes() {
        let attr = attr.map_err(malformed)?;
        if attr.key.as_ref().as_bytes() == name {
            let value = attr
                .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                .map_err(malformed)?;
            return Ok(Some(value.into_owned()));
        }
    }
    Ok(None)
}

/// Reads every collection entry's key and BPM. Entries without a usable
/// location are skipped.
pub fn read_key_bpm(bytes: &[u8]) -> Result<Vec<TraktorKeyBpm>, TraktorError> {
    let startup_volume = scan(bytes)?.startup_volume;
    let text = std::str::from_utf8(bytes).map_err(malformed)?;
    let mut reader = Reader::from_str(text.trim_start_matches('\u{feff}'));
    reader.config_mut().trim_text(true);

    let mut out = Vec::new();
    let mut in_collection = false;
    let mut entry: Option<Entry> = None;
    let mut depth_in_entry = 0usize;
    loop {
        let event = reader.read_event().map_err(malformed)?;
        let (e, is_start) = match &event {
            Event::Start(e) => (e, true),
            Event::Empty(e) => (e, false),
            Event::End(end) => {
                let name = end.name();
                let name = name.as_ref().as_bytes();
                if entry.is_some() {
                    if depth_in_entry == 0 && name == b"ENTRY" {
                        if let Some(done) = entry.take().and_then(|e| finish(e, &startup_volume)) {
                            out.push(done);
                        }
                    } else {
                        depth_in_entry = depth_in_entry.saturating_sub(1);
                    }
                } else if name == b"COLLECTION" {
                    in_collection = false;
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let name = e.name();
        let name = name.as_ref().as_bytes();
        if let Some(current) = entry.as_mut() {
            match name {
                b"LOCATION" => {
                    current.volume = attr(e, b"VOLUME")?;
                    current.dir = attr(e, b"DIR")?;
                    current.file = attr(e, b"FILE")?;
                }
                b"TEMPO" => {
                    current.bpm = attr(e, b"BPM")?
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .filter(|b| b.is_finite() && *b > 0.0);
                }
                b"INFO" => {
                    current.key_text = attr(e, b"KEY")?
                        .map(|k| k.trim().to_string())
                        .filter(|k| !k.is_empty());
                }
                b"MUSICAL_KEY" => {
                    current.musical_key = attr(e, b"VALUE")?.and_then(|v| v.trim().parse().ok());
                }
                _ => {}
            }
            if is_start {
                depth_in_entry += 1;
            }
        } else if in_collection && name == b"ENTRY" {
            if is_start {
                entry = Some(Entry::default());
                depth_in_entry = 0;
            }
        } else if name == b"COLLECTION" && is_start {
            in_collection = true;
        }
    }
    Ok(out)
}

fn finish(entry: Entry, startup_volume: &str) -> Option<TraktorKeyBpm> {
    let key = format!("{}{}{}", entry.volume?, entry.dir?, entry.file?);
    Some(TraktorKeyBpm {
        path: path_from_key(&key, startup_volume)?,
        bpm: entry.bpm,
        key_text: entry.key_text,
        musical_key: entry.musical_key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="20"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor Pro 4"></HEAD>
<COLLECTION ENTRIES="3">
<ENTRY TITLE="A"><LOCATION DIR="/:Users/:dj/:Music/:" FILE="a: b.mp3" VOLUME="Macintosh HD" VOLUMEID="Macintosh HD"></LOCATION>
<INFO BITRATE="320000" KEY="8m"></INFO><TEMPO BPM="128.000046" BPM_QUALITY="100.000000"></TEMPO><MUSICAL_KEY VALUE="21"></MUSICAL_KEY>
</ENTRY>
<ENTRY TITLE="B"><LOCATION DIR="/:Sets/:" FILE="b.flac" VOLUME="Gig" VOLUMEID="x"></LOCATION>
<MUSICAL_KEY VALUE="12"/>
</ENTRY>
<ENTRY TITLE="No location"><INFO KEY="1m"/></ENTRY>
</COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="1"><NODE TYPE="PLAYLIST" NAME="P"><PLAYLIST ENTRIES="1" TYPE="LIST" UUID="u"><ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD/:Users/:dj/:Music/:a.mp3"></PRIMARYKEY></ENTRY></PLAYLIST></NODE></SUBNODES></NODE></PLAYLISTS>
</NML>
"#;

    #[test]
    fn reads_collection_entries_only() {
        let tracks = read_key_bpm(NML.as_bytes()).expect("read");
        assert_eq!(
            tracks,
            [
                TraktorKeyBpm {
                    path: "/Users/dj/Music/a: b.mp3".into(),
                    bpm: Some(128.000_046),
                    key_text: Some("8m".into()),
                    musical_key: Some(21),
                },
                TraktorKeyBpm {
                    path: "/Volumes/Gig/Sets/b.flac".into(),
                    bpm: None,
                    key_text: None,
                    musical_key: Some(12),
                },
            ]
        );
    }

    #[test]
    fn reads_the_fixture_collections() {
        for name in ["collection-tp3-overtone.nml", "collection-tp4.nml"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(name);
            let bytes = std::fs::read(&path).expect("fixture");
            let tracks = read_key_bpm(&bytes).expect("read");
            assert!(!tracks.is_empty(), "{name}");
            assert!(tracks.iter().any(|t| t.bpm.is_some()), "{name}");
        }
    }
}
