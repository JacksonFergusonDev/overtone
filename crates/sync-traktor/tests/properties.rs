//! Adversarial property tests for Traktor's streaming `quick-xml` passthrough
//! patcher (`scan`, `patch`, `verify`, `render_overtone_folder`) and track key
//! encoding (`location_for`, `path_from_key`).

use std::path::PathBuf;

use overtone_sync_traktor::{
    DEFAULT_STARTUP_VOLUME, PlaylistNode, location_for, patch, path_from_key,
    render_overtone_folder, scan, verify,
};
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

fn config(default: u32) -> ProptestConfig {
    let mut config = ProptestConfig::default();
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = default;
    }
    config.failure_persistence = Some(Box::new(FileFailurePersistence::WithSource(
        "proptest-regressions",
    )));
    config
}

fn escape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\t' => out.push_str("&#x9;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Safe XML 1.0 text including XML metacharacters, entities, Unicode, and newlines.
fn xml_text() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9 &\"'<>é日🎧:_/\\-\n]{1,28}"
}

fn track_path_components() -> impl Strategy<Value = Vec<String>> {
    // Windows treats `<letter>:` as a drive prefix in `PathBuf::push`, so only
    // include colons in path components on Unix.
    #[cfg(unix)]
    let pattern = "[a-zA-Z0-9 _.:é-]{1,12}";
    #[cfg(not(unix))]
    let pattern = "[a-zA-Z0-9 _.é-]{1,12}";
    prop::collection::vec(pattern, 1..5).prop_filter("normal non-dot path components", |parts| {
        parts.iter().all(|p| p != "." && p != "..")
    })
}

fn playlist_tree(keys: Vec<String>, depth: u32) -> BoxedStrategy<PlaylistNode> {
    let leaf = (
        xml_text(),
        prop::sample::subsequence(keys.clone(), 0..=keys.len()),
    )
        .prop_map(|(name, ks)| PlaylistNode::Playlist { name, keys: ks });
    if depth == 0 {
        return leaf.boxed();
    }
    prop_oneof![
        3 => leaf,
        1 => (
            xml_text(),
            prop::collection::vec(playlist_tree(keys, depth - 1), 0..4),
        )
            .prop_map(|(name, children)| PlaylistNode::Folder { name, children }),
    ]
    .boxed()
}

#[derive(Debug, Clone)]
struct NmlSpec {
    version: &'static str,
    bom: bool,
    crlf: bool,
    has_existing_overtone: bool,
    has_nested_user_overtone: bool,
    decoy_count_attr: bool,
    single_quoted_count: bool,
    unmodeled_attr: String,
    lyrics: String,
    tracks: Vec<PathBuf>,
}

fn nml_spec() -> impl Strategy<Value = NmlSpec> {
    (
        prop_oneof![Just("19"), Just("20")],
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        "[a-zA-Z0-9 &<>\"'é]{0,20}",
        "[a-zA-Z0-9 \n&\"'<>é]{0,40}",
        prop::collection::vec(track_path_components(), 1..6),
    )
        .prop_map(
            |(
                version,
                bom,
                crlf,
                has_existing_overtone,
                has_nested_user_overtone,
                decoy_count_attr,
                single_quoted_count,
                unmodeled_attr,
                lyrics,
                paths,
            )| {
                let tracks: Vec<PathBuf> = paths
                    .into_iter()
                    .enumerate()
                    .map(|(i, parts)| {
                        let mut p = PathBuf::from("/Users/dj");
                        for part in parts {
                            p.push(part);
                        }
                        p.push(if i % 3 == 0 {
                            format!("track_{i}.stem.mp4")
                        } else {
                            format!("track_{i}.flac")
                        });
                        p
                    })
                    .collect();
                NmlSpec {
                    version,
                    bom,
                    crlf,
                    has_existing_overtone,
                    has_nested_user_overtone,
                    decoy_count_attr,
                    single_quoted_count,
                    unmodeled_attr,
                    lyrics,
                    tracks,
                }
            },
        )
}

fn build_nml(spec: &NmlSpec) -> (Vec<u8>, Vec<String>) {
    let nl = if spec.crlf { "\r\n" } else { "\n" };
    let mut keys = Vec::new();
    let mut entries = String::new();
    for (i, path) in spec.tracks.iter().enumerate() {
        let loc = location_for(path, DEFAULT_STARTUP_VOLUME).expect("location");
        keys.push(loc.key());
        // Include TP3/TP4 unmodeled attributes, `<GRID>`, `<STEMS>`, `<CUE_V2>`,
        // multiline `KEY_LYRICS`, XML comments, and CDATA.
        entries.push_str(&format!(
            "<ENTRY MODIFIED_DATE=\"2026/12/28\" TITLE=\"T{i}\" X_CUSTOM=\"{}\">\
<LOCATION DIR=\"{}\" FILE=\"{}\" VOLUME=\"{}\" VOLUMEID=\"vol1\"></LOCATION>\
<INFO KEY_LYRICS=\"{}\" COMMENT=\"hi &amp; bye\"></INFO>\
<TEMPO BPM=\"128.000000\" BPM_QUALITY=\"100.000000\"></TEMPO>\
<CUE_V2 NAME=\"AutoGrid\" DISPL_ORDER=\"0\" TYPE=\"4\" START=\"100.5\" LEN=\"0.0\" REPEATS=\"-1\" HOTCUE=\"0\"><GRID BPM=\"128.0\"></GRID></CUE_V2>\
<STEMS VERSION=\"1\"><!-- keep comment --><![CDATA[raw <stem> & data]]></STEMS>\
</ENTRY>{nl}",
            escape_xml(&spec.unmodeled_attr),
            escape_xml(&loc.dir),
            escape_xml(&loc.file),
            escape_xml(&loc.volume),
            escape_xml(&spec.lyrics),
        ));
    }

    let mut root_children = String::new();
    let mut count = 1usize;
    if spec.has_nested_user_overtone {
        // User's own folder named "Overtone" nested under another folder MUST NOT be touched!
        root_children.push_str(&format!(
            "<NODE TYPE=\"FOLDER\" NAME=\"My Sets\"><SUBNODES COUNT=\"1\">\
<NODE TYPE=\"FOLDER\" NAME=\"Overtone\"><SUBNODES COUNT=\"1\">\
<NODE TYPE=\"PLAYLIST\" NAME=\"KeepMe\"><PLAYLIST ENTRIES=\"0\" TYPE=\"LIST\" UUID=\"11111111111111111111111111111111\"></PLAYLIST>{nl}</NODE>{nl}\
</SUBNODES>{nl}</NODE>{nl}\
</SUBNODES>{nl}</NODE>{nl}"
        ));
    } else {
        root_children.push_str(&format!(
            "<NODE TYPE=\"PLAYLIST\" NAME=\"Mine\"><PLAYLIST ENTRIES=\"0\" TYPE=\"LIST\" UUID=\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"></PLAYLIST>{nl}</NODE>{nl}"
        ));
    }
    if spec.has_existing_overtone {
        count += 1;
        root_children.push_str(&format!(
            "<NODE TYPE=\"FOLDER\" NAME=\"Overtone\"><SUBNODES COUNT=\"0\"></SUBNODES>{nl}</NODE>{nl}"
        ));
    }

    // Exercise the attr_value_span decoy bug: an earlier attribute whose quoted
    // value contains `COUNT="999"` must never trick the splicer!
    let decoy = if spec.decoy_count_attr {
        " EXTRA='foo COUNT=\"999\"'"
    } else {
        ""
    };
    let count_attr = if spec.single_quoted_count {
        format!("COUNT='{count}'")
    } else {
        format!("COUNT=\"{count}\"")
    };

    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>{nl}\
<NML VERSION=\"{}\"><HEAD COMPANY=\"www.native-instruments.com\" PROGRAM=\"Traktor Pro 4\"></HEAD>{nl}\
<COLLECTION ENTRIES=\"{}\">{entries}</COLLECTION>{nl}\
<PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES{decoy} {count_attr}>{root_children}</SUBNODES>{nl}</NODE>{nl}</PLAYLISTS>{nl}\
<INDEXING></INDEXING>{nl}</NML>{nl}",
        spec.version,
        spec.tracks.len(),
    );
    let mut bytes = Vec::new();
    if spec.bom {
        bytes.extend_from_slice(b"\xEF\xBB\xBF");
    }
    bytes.extend_from_slice(body.as_bytes());
    (bytes, keys)
}

fn collect_keys(nodes: &[PlaylistNode], out: &mut Vec<String>) {
    for node in nodes {
        match node {
            PlaylistNode::Folder { children, .. } => collect_keys(children, out),
            PlaylistNode::Playlist { keys, .. } => out.extend(keys.iter().cloned()),
        }
    }
}

proptest! {
    #![proptest_config(config(96))]

    /// Patching arbitrary TP3/TP4 `collection.nml` files preserves every byte
    /// outside the Overtone subtree, passes `verify`, is idempotent, keeps
    /// nested user folders named "Overtone" intact, and cleanly removes the
    /// folder on `None`.
    #[test]
    fn traktor_patch_preserves_everything_and_is_idempotent(
        (spec, nodes) in nml_spec().prop_flat_map(|spec| {
            let (_, keys) = build_nml(&spec);
            let tree = prop::collection::vec(playlist_tree(keys, 2), 0..4);
            (Just(spec), tree)
        }),
    ) {
        let (original, _) = build_nml(&spec);
        let initial = scan(&original).expect("generated NML scans");
        let rendered = render_overtone_folder(&nodes, initial.newline);

        let patched = patch(&original, Some(&rendered)).expect("patch succeeds");
        let after = verify(&original, &patched, Some(&rendered)).expect("verify passes");

        // Every expected playlist key inside the Overtone tree was parsed back.
        let mut expected_keys = Vec::new();
        collect_keys(&nodes, &mut expected_keys);
        prop_assert_eq!(&after.overtone_keys, &expected_keys);

        // User's own nested "Overtone" folder must remain intact.
        if spec.has_nested_user_overtone {
            let patched_str = std::str::from_utf8(&patched).unwrap();
            prop_assert!(patched_str.contains("NAME=\"KeepMe\""));
        }

        // Decoy attribute must never be mutated!
        if spec.decoy_count_attr {
            let patched_str = std::str::from_utf8(&patched).unwrap();
            prop_assert!(patched_str.contains("EXTRA='foo COUNT=\"999\"'"));
        }

        // Idempotency: patching twice with the same rendered folder produces
        // byte-identical output.
        let patched_twice = patch(&patched, Some(&rendered)).expect("second patch");
        prop_assert_eq!(&patched_twice, &patched, "patch is not idempotent");

        // Removal: patching with None removes the Overtone folder cleanly and
        // passes verify.
        let removed = patch(&patched, None).expect("remove patch");
        let after_remove = verify(&patched, &removed, None).expect("verify remove");
        prop_assert!(after_remove.overtone_span.is_none());
        if !spec.has_existing_overtone {
            prop_assert_eq!(&removed, &original, "add then remove should restore exact original");
        }
    }

    /// Arbitrary, malformed, or truncated bytes into `scan`/`patch` return
    /// `Err(...)` cleanly without panicking.
    #[test]
    fn traktor_malformed_xml_never_panics(
        bytes in prop::collection::vec(any::<u8>(), 0..400),
    ) {
        let _ = scan(&bytes);
        let _ = patch(&bytes, Some("<NODE TYPE=\"FOLDER\" NAME=\"Overtone\"><SUBNODES COUNT=\"0\"></SUBNODES>\n</NODE>\n"));
        let _ = patch(&bytes, None);
    }

    /// Truncating or mutating a valid `collection.nml` never panics.
    #[test]
    fn traktor_mutated_or_truncated_nml_never_panics(
        spec in nml_spec(),
        flips in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..8),
        cut in prop::option::of(any::<prop::sample::Index>()),
    ) {
        let (mut bytes, _) = build_nml(&spec);
        for (idx, val) in flips {
            let at = idx.index(bytes.len());
            bytes[at] ^= val | 1;
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len()));
        }
        if let Ok(scanned) = scan(&bytes) {
            let folder = render_overtone_folder(&[], scanned.newline);
            if let Ok(patched) = patch(&bytes, Some(&folder)) {
                let _ = verify(&bytes, &patched, Some(&folder));
            }
        }
    }

    /// Unix absolute paths with colons, spaces, Unicode, and external volumes
    /// round-trip through `location_for` -> `path_from_key`.
    #[cfg(unix)]
    #[test]
    fn traktor_track_keys_round_trip(
        external in any::<bool>(),
        volume in "[a-zA-Z0-9 _-]{1,12}",
        parts in track_path_components(),
    ) {
        let startup = "Macintosh HD";
        prop_assume!(volume != startup);
        let mut path = if external {
            PathBuf::from("/Volumes").join(&volume)
        } else {
            PathBuf::from("/Users/dj")
        };
        for part in &parts {
            path.push(part);
        }
        let loc = location_for(&path, startup).expect("location_for");
        let key = loc.key();
        let back = path_from_key(&key, startup);
        prop_assert_eq!(back, Some(path), "key was {:?}", key);
    }
}

#[test]
fn decoy_count_inside_preceding_attribute_is_not_corrupted() {
    let nml = br#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="20"><COLLECTION ENTRIES="0"></COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES EXTRA='note COUNT="99"' COUNT="0"></SUBNODES>
</NODE>
</PLAYLISTS>
</NML>
"#;
    let folder = render_overtone_folder(&[], "\n");
    let patched = patch(nml, Some(&folder)).expect("patch");
    let text = std::str::from_utf8(&patched).unwrap();
    assert!(
        text.contains("EXTRA='note COUNT=\"99\"'"),
        "decoy corrupted: {text}"
    );
    assert!(
        text.contains("COUNT=\"1\""),
        "real COUNT not updated: {text}"
    );
    verify(nml, &patched, Some(&folder)).expect("verify");
}
