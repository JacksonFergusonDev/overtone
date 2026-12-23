//! Source links and descriptions of DJ sets in MP3 and M4A files.

mod common;

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::AudioFile;
use lofty::mp4::{Atom, AtomData, AtomIdent, Ilst, Mp4File};
use overtone_audio::analysis::dj_set::read_set_tags;
use tempfile::TempDir;

const URL: &str = "https://example.com/set";

fn txxx(description: &str, value: &str) -> Vec<u8> {
    let mut body = vec![0];
    body.extend_from_slice(description.as_bytes());
    body.push(0);
    body.extend_from_slice(value.as_bytes());
    body
}

fn m4a(dir: &TempDir, atoms: Vec<(AtomIdent<'static>, &str)>) -> std::path::PathBuf {
    let path = dir.path().join("set.m4a");
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/noise-aac-128k.m4a"
        ),
        &path,
    )
    .expect("copy fixture");
    let mut file = std::fs::File::open(&path).expect("open");
    let mut mp4 = Mp4File::read_from(&mut file, ParseOptions::new()).expect("read");
    let mut ilst = Ilst::default();
    for (ident, value) in atoms {
        ilst.insert(Atom::new(ident, AtomData::UTF8(value.into())));
    }
    mp4.set_ilst(ilst);
    mp4.save_to_path(&path, WriteOptions::default())
        .expect("save");
    path
}

#[test]
fn reads_mp3_custom_text_frames() {
    let dir = TempDir::new().expect("dir");
    let tag = common::id3_tag(
        4,
        &[
            ("TXXX", 0, txxx("purl", URL)),
            ("TXXX", 0, txxx("description", "Recorded live")),
            ("TXXX", 0, txxx("other", "Not this, although it is longer")),
        ],
        0,
    );
    let tags = read_set_tags(&common::mp3(dir.path(), "set.mp3", &tag));
    assert_eq!(tags.source_url.as_deref(), Some(URL));
    assert_eq!(tags.description.as_deref(), Some("Recorded live"));
}

#[test]
fn reads_m4a_descriptions_and_links() {
    let dir = TempDir::new().expect("dir");
    let path = m4a(
        &dir,
        vec![
            (AtomIdent::Fourcc(*b"ldes"), "Recorded live at the festival"),
            (AtomIdent::Fourcc(*b"desc"), "Recorded live"),
            (AtomIdent::Fourcc(*b"\xa9cmt"), "https://example.com/other"),
            (
                AtomIdent::Freeform {
                    mean: "com.apple.iTunes".into(),
                    name: "PURL".into(),
                },
                URL,
            ),
        ],
    );
    let tags = read_set_tags(&path);
    assert_eq!(tags.source_url.as_deref(), Some(URL));
    assert_eq!(
        tags.description.as_deref(),
        Some("Recorded live at the festival")
    );
}

#[test]
fn uses_a_comment_that_is_only_a_link() {
    let dir = TempDir::new().expect("dir");
    let comment = |value| m4a(&dir, vec![(AtomIdent::Fourcc(*b"\xa9cmt"), value)]);
    assert_eq!(
        read_set_tags(&comment(URL)).source_url.as_deref(),
        Some(URL)
    );
    let sentence = comment("Get it at https://example.com/set");
    assert_eq!(read_set_tags(&sentence).source_url, None);
}
