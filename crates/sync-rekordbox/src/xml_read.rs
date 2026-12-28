//! A minimal reader for the files [`crate::to_xml`] writes, enough to
//! diff an export against the previous one and to test round trips. It
//! ignores elements and attributes it doesn't model.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::RekordboxError;
use crate::model::{PlaylistNode, RekordboxXml, XmlTrack};
use crate::uri::location_from_uri;

struct OpenNode {
    name: String,
    is_playlist: bool,
    children: Vec<PlaylistNode>,
    track_ids: Vec<u32>,
}

impl OpenNode {
    fn finish(self) -> PlaylistNode {
        if self.is_playlist {
            PlaylistNode::Playlist {
                name: self.name,
                track_ids: self.track_ids,
            }
        } else {
            PlaylistNode::Folder {
                name: self.name,
                children: self.children,
            }
        }
    }
}

fn xml_err(err: impl std::fmt::Display) -> RekordboxError {
    RekordboxError::Xml(err.to_string())
}

fn attrs(e: &BytesStart<'_>) -> Result<Vec<(String, String)>, RekordboxError> {
    e.attributes()
        .map(|attr| {
            let attr = attr.map_err(xml_err)?;
            let key = attr.key.as_ref().to_string();
            let value = attr
                .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                .map_err(xml_err)?
                .into_owned();
            Ok((key, value))
        })
        .collect()
}

fn get<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn parse_num<T: std::str::FromStr>(attrs: &[(String, String)], key: &str) -> Option<T> {
    get(attrs, key).and_then(|v| v.parse().ok())
}

fn text(attrs: &[(String, String)], key: &str) -> Option<String> {
    get(attrs, key).map(str::to_string)
}

fn track_from(
    attrs: &[(String, String)],
    allow_missing_locations: bool,
) -> Result<XmlTrack, RekordboxError> {
    let track_id = parse_num(attrs, "TrackID")
        .ok_or_else(|| RekordboxError::Xml("TRACK without a TrackID".into()))?;
    let location = get(attrs, "Location")
        .and_then(location_from_uri)
        .or_else(|| allow_missing_locations.then(Default::default))
        .ok_or_else(|| RekordboxError::Xml(format!("TRACK {track_id} has no usable Location")))?;
    Ok(XmlTrack {
        track_id,
        location,
        name: text(attrs, "Name"),
        artist: text(attrs, "Artist"),
        album: text(attrs, "Album"),
        genre: text(attrs, "Genre"),
        kind: text(attrs, "Kind"),
        size_bytes: parse_num(attrs, "Size"),
        total_time_s: parse_num(attrs, "TotalTime"),
        average_bpm: parse_num::<f64>(attrs, "AverageBpm").filter(|v| v.is_finite() && *v > 0.0),
        tonality: text(attrs, "Tonality"),
        bit_rate_kbps: parse_num(attrs, "BitRate"),
        sample_rate_hz: parse_num(attrs, "SampleRate"),
        comments: text(attrs, "Comments"),
        remixer: text(attrs, "Remixer"),
        label: text(attrs, "Label"),
        year: parse_num(attrs, "Year"),
        date_added: text(attrs, "DateAdded"),
    })
}

/// Parses a `rekordbox.xml` written by Overtone (or any file of the same
/// shape). Playlist nodes outside `ROOT` are ignored.
pub fn parse_xml(s: &str) -> Result<RekordboxXml, RekordboxError> {
    parse(s, false)
}

/// Retain track IDs with no local location so playlist imports can report their
/// unavailable references alongside the files that can be imported.
pub fn parse_playlist_xml(s: &str) -> Result<RekordboxXml, RekordboxError> {
    parse(s, true)
}

fn parse(s: &str, allow_missing_locations: bool) -> Result<RekordboxXml, RekordboxError> {
    let mut reader = Reader::from_str(s);
    let mut doc = RekordboxXml::default();
    let mut in_collection = false;
    let mut in_playlists = false;
    let mut stack: Vec<OpenNode> = Vec::new();
    let mut saw_root = false;
    let mut root_closed = false;

    loop {
        let event = reader.read_event().map_err(xml_err)?;
        let (element, is_empty) = match &event {
            Event::Start(e) => (Some(e), false),
            Event::Empty(e) => (Some(e), true),
            Event::Eof => break,
            Event::End(e) => {
                match e.name().as_ref() {
                    "DJ_PLAYLISTS" => root_closed = true,
                    "COLLECTION" => in_collection = false,
                    "PLAYLISTS" => in_playlists = false,
                    "NODE" => close_node(&mut stack, &mut doc),
                    _ => {}
                }
                continue;
            }
            _ => continue,
        };
        let Some(e) = element else { continue };
        let a = attrs(e)?;
        match e.name().as_ref() {
            "DJ_PLAYLISTS" => {
                if saw_root {
                    return Err(RekordboxError::Xml(
                        "more than one DJ_PLAYLISTS element".into(),
                    ));
                }
                saw_root = true;
                root_closed = is_empty;
            }
            "PRODUCT" => doc.product_version = get(&a, "Version").unwrap_or_default().to_string(),
            "COLLECTION" => in_collection = !is_empty,
            "PLAYLISTS" => in_playlists = !is_empty,
            "TRACK" if in_collection => doc.tracks.push(track_from(&a, allow_missing_locations)?),
            "TRACK" if in_playlists => {
                let id = parse_num(&a, "Key")
                    .ok_or_else(|| RekordboxError::Xml("playlist TRACK without a Key".into()))?;
                if let Some(open) = stack.last_mut() {
                    open.track_ids.push(id);
                }
            }
            "NODE" if in_playlists => {
                stack.push(OpenNode {
                    name: get(&a, "Name").unwrap_or_default().to_string(),
                    is_playlist: get(&a, "Type") == Some("1"),
                    children: Vec::new(),
                    track_ids: Vec::new(),
                });
                if is_empty {
                    close_node(&mut stack, &mut doc);
                }
            }
            _ => {}
        }
    }
    if !saw_root {
        return Err(RekordboxError::Xml("no DJ_PLAYLISTS element".into()));
    }
    if !root_closed {
        return Err(RekordboxError::Xml(
            "incomplete DJ_PLAYLISTS document".into(),
        ));
    }
    Ok(doc)
}

/// Finishes the innermost open node. The outermost one is `ROOT`, whose
/// children become the document's playlists.
fn close_node(stack: &mut Vec<OpenNode>, doc: &mut RekordboxXml) {
    let Some(open) = stack.pop() else { return };
    if stack.is_empty() {
        doc.playlists = open.children;
    } else if let Some(parent) = stack.last_mut() {
        parent.children.push(open.finish());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_import_reports_missing_locations_without_accepting_truncated_xml() {
        let xml = r#"<DJ_PLAYLISTS><COLLECTION><TRACK TrackID="1" Location="stream://example"/></COLLECTION>
            <PLAYLISTS><NODE Type="0" Name="ROOT"><NODE Type="1" Name="Test"><TRACK Key="1"/></NODE></NODE></PLAYLISTS>
            </DJ_PLAYLISTS>"#;
        assert!(parse_xml(xml).is_err());
        let result = parse_playlist_xml(xml).expect("collection without local location");
        assert_eq!(result.tracks[0].track_id, 1);
        assert!(result.tracks[0].location.as_os_str().is_empty());
        assert!(matches!(
            result.playlists.as_slice(),
            [PlaylistNode::Playlist { track_ids, .. }] if track_ids == &[1]
        ));
        assert!(parse_playlist_xml(xml.trim_end_matches("</DJ_PLAYLISTS>")).is_err());
    }
}
