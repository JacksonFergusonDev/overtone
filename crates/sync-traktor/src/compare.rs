//! Comparing two versions of `collection.nml`, to say what restoring a
//! backup would undo.

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::scan::{attr, malformed};
use crate::{OVERTONE_FOLDER, TraktorError};

/// What a collection holds, down to a hash of each part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionSummary {
    /// Each collection entry by its key.
    pub entries: BTreeMap<String, [u8; 32]>,
    /// Each playlist outside the `Overtone` folder by its folders and name.
    pub playlists: BTreeMap<Vec<String>, [u8; 32]>,
    /// Each playlist inside the `Overtone` folder by its folders and name
    /// below it: how many tracks it has, and a hash.
    pub overtone_playlists: BTreeMap<Vec<String>, (usize, [u8; 32])>,
    /// Sorting, indexing, and everything else outside those.
    pub rest: [u8; 32],
}

/// Differences between two versions of a map.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Only in the first.
    pub added: usize,
    pub changed: usize,
    /// Only in the second.
    pub removed: usize,
}

/// Counts what differs between `now` and the earlier `then`.
pub fn count_changes<K: Ord, V: PartialEq>(now: &BTreeMap<K, V>, then: &BTreeMap<K, V>) -> Counts {
    Counts {
        added: now.keys().filter(|key| !then.contains_key(*key)).count(),
        changed: now
            .iter()
            .filter(|(key, value)| then.get(*key).is_some_and(|old| old != *value))
            .count(),
        removed: then.keys().filter(|key| !now.contains_key(*key)).count(),
    }
}

/// A `NODE` that is open while reading, and where its element starts.
struct Node {
    name: String,
    is_playlist: bool,
    start: usize,
    tracks: usize,
}

/// Reads a collection. Check it with [`crate::scan()`] first.
pub fn summarize(bytes: &[u8]) -> Result<CollectionSummary, TraktorError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut out = CollectionSummary::default();
    let mut rest = blake3::Hasher::new();
    let mut in_collection = false;
    let mut in_playlists = false;
    let mut nodes: Vec<Node> = Vec::new();
    // Where the current collection entry starts, and its key once known.
    let mut entry: Option<(usize, String)> = None;
    loop {
        let start = position(&reader);
        let event = reader.read_event().map_err(malformed)?;
        let end = position(&reader);
        // The two sections' own tags hold counts that change with their
        // contents, so they aren't part of the rest either.
        let mut counted = in_collection || in_playlists;
        match &event {
            Event::Eof => break,
            Event::Start(e) => match e.name().as_ref().as_bytes() {
                b"COLLECTION" => (in_collection, counted) = (true, true),
                b"PLAYLISTS" => (in_playlists, counted) = (true, true),
                b"ENTRY" if in_collection => entry = Some((start, String::new())),
                b"NODE" if in_playlists => nodes.push(Node {
                    name: attr(e, b"NAME")?.unwrap_or_default(),
                    is_playlist: attr(e, b"TYPE")?.as_deref() != Some("FOLDER"),
                    start,
                    tracks: 0,
                }),
                _ => {}
            },
            Event::End(e) => match e.name().as_ref().as_bytes() {
                b"COLLECTION" => in_collection = false,
                b"PLAYLISTS" => in_playlists = false,
                b"ENTRY" if in_collection => {
                    if let Some((start, key)) = entry.take() {
                        let hash = blake3::hash(&bytes[start..end]);
                        out.entries.insert(key, *hash.as_bytes());
                    }
                }
                b"NODE" if in_playlists => close_node(&mut nodes, bytes, end, &mut out),
                _ => {}
            },
            _ => {}
        }
        if let Event::Start(e) | Event::Empty(e) = &event {
            match e.name().as_ref().as_bytes() {
                b"LOCATION" => {
                    if let Some((_, key)) = &mut entry {
                        *key = location_key(e)?;
                    }
                }
                b"ENTRY" if in_playlists => {
                    if let Some(node) = nodes.last_mut() {
                        node.tracks += 1;
                    }
                }
                _ => {}
            }
        }
        if !counted {
            rest.update(&bytes[start..end]);
        }
    }
    out.rest = *rest.finalize().as_bytes();
    Ok(out)
}

fn position(reader: &Reader<&[u8]>) -> usize {
    usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX)
}

fn location_key(e: &BytesStart<'_>) -> Result<String, TraktorError> {
    let mut key = String::new();
    for name in [b"VOLUME".as_slice(), b"DIR", b"FILE"] {
        key.push_str(&attr(e, name)?.unwrap_or_default());
    }
    Ok(key)
}

fn close_node(nodes: &mut Vec<Node>, bytes: &[u8], end: usize, out: &mut CollectionSummary) {
    let Some(node) = nodes.pop().filter(|node| node.is_playlist) else {
        return;
    };
    // Without `$ROOT`, the folder everything is in.
    let mut path: Vec<String> = nodes.iter().skip(1).map(|n| n.name.clone()).collect();
    path.push(node.name);
    let hash = *blake3::hash(&bytes[node.start..end]).as_bytes();
    if path.len() > 1 && path[0] == OVERTONE_FOLDER {
        out.overtone_playlists
            .insert(path.split_off(1), (node.tracks, hash));
    } else {
        out.playlists.insert(path, hash);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<NML VERSION="20"><HEAD></HEAD>
<COLLECTION ENTRIES="2"><ENTRY TITLE="A"><LOCATION DIR="/:m/:" FILE="a.mp3" VOLUME="HD"></LOCATION></ENTRY>
<ENTRY TITLE="B"><LOCATION DIR="/:m/:" FILE="b.mp3" VOLUME="HD"/></ENTRY></COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="2"><NODE TYPE="FOLDER" NAME="Overtone"><SUBNODES COUNT="1"><NODE TYPE="PLAYLIST" NAME="Dubs"><PLAYLIST ENTRIES="1"><ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:a.mp3"></PRIMARYKEY></ENTRY></PLAYLIST></NODE></SUBNODES></NODE><NODE TYPE="PLAYLIST" NAME="Mine"><PLAYLIST ENTRIES="0"></PLAYLIST></NODE></SUBNODES></NODE></PLAYLISTS>
<INDEXING></INDEXING></NML>
"#;

    #[test]
    fn tells_tracks_playlists_and_the_rest_apart() {
        let then = summarize(NML.as_bytes()).expect("summarize");
        assert_eq!(then.entries.len(), 2);
        assert_eq!(
            then.playlists.keys().collect::<Vec<_>>(),
            [&vec!["Mine".to_string()]]
        );
        assert_eq!(then.overtone_playlists[&vec!["Dubs".to_string()]].0, 1);

        let now = NML
            .replace(r#"TITLE="A""#, r#"TITLE="A2""#)
            .replace("b.mp3", "c.mp3")
            .replace(r#"ENTRIES="2""#, r#"ENTRIES="3""#)
            .replace(r#"NAME="Dubs""#, r#"NAME="Deep""#);
        let now = summarize(now.as_bytes()).expect("summarize");
        assert_eq!(
            count_changes(&now.entries, &then.entries),
            Counts {
                added: 1,
                changed: 1,
                removed: 1
            }
        );
        assert_eq!(
            count_changes(&now.playlists, &then.playlists),
            Counts::default(),
            "Overtone's own playlists don't count"
        );
        assert_eq!(now.rest, then.rest);

        let sorted = NML.replace("<INDEXING>", "<INDEXING X=\"1\">");
        assert_ne!(
            summarize(sorted.as_bytes()).expect("summarize").rest,
            then.rest
        );
    }
}
