//! Properties of the Comment splicer and the independent walkers, through the
//! public API: `write_comment`, `raw::inspect`, `hash_payload`, `read_metadata`.
//!
//! For every generated file, writing a Comment must
//! 1. succeed (the generators only build layouts the writer claims to support),
//! 2. leave the audio payload hash unchanged,
//! 3. read back as the requested Comment,
//! 4. leave every other frame, block, and chunk byte-identical, and
//! 5. leave the bytes after the audio untouched.

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use overtone_audio::hash::hash_payload;
use overtone_audio::tags::raw::{self, Container, Layout};
use overtone_audio::tags::{WriteOutcome, read_metadata, write_comment};
use overtone_fs::ProtectedRoots;
use overtone_testkit::{Fixture, Signal, write_fixture};
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use tempfile::TempDir;

/// `default` cases, or `PROPTEST_CASES` when set for a deeper run. A failing
/// input is saved in `proptest-regressions/`; commit that file.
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

// ---------- byte helpers (test-side, independent of the code under test) ----------

fn unsync(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, b) in bytes.iter().enumerate() {
        out.push(*b);
        if *b == 0xFF && bytes.get(i + 1).is_none_or(|n| *n == 0 || *n >= 0xE0) {
            out.push(0);
        }
    }
    out
}

fn synchsafe(v: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| u8::try_from((v >> shift) & 0x7F).unwrap())
}

/// Bytes biased towards the values unsynchronisation cares about.
fn nonempty_bytes(max: usize) -> impl Strategy<Value = Vec<u8>> {
    tricky_bytes(max).prop_filter("the walker refuses empty frames", |b| !b.is_empty())
}

fn tricky_bytes(max: usize) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(
        prop_oneof![
            3 => any::<u8>(),
            2 => Just(0xFFu8),
            1 => Just(0x00u8),
            1 => 0xE0u8..=0xFF,
        ],
        0..max,
    )
}

#[derive(Debug, Clone)]
struct Frame {
    id: &'static str,
    unsynced: bool,
    body: Vec<u8>,
}

fn comm(lang: [u8; 3], desc: &str, text: &str) -> Vec<u8> {
    let mut body = vec![0];
    body.extend_from_slice(&lang);
    body.extend_from_slice(desc.as_bytes());
    body.push(0);
    body.extend_from_slice(text.as_bytes());
    body
}

fn frame_strategy() -> impl Strategy<Value = Frame> {
    prop_oneof![
        (any::<bool>(), nonempty_bytes(300)).prop_map(|(unsynced, body)| Frame {
            id: "GEOB",
            unsynced,
            body
        }),
        (any::<bool>(), nonempty_bytes(300)).prop_map(|(unsynced, body)| Frame {
            id: "PRIV",
            unsynced,
            body
        }),
        (any::<bool>(), nonempty_bytes(100)).prop_map(|(unsynced, body)| Frame {
            id: "UFID",
            unsynced,
            body
        }),
        "[a-zA-Z0-9 ]{0,24}".prop_map(|t| Frame {
            id: "TIT2",
            unsynced: false,
            body: [&[3u8][..], t.as_bytes()].concat()
        }),
        // Another COMM frame, with a different description than the target's.
        ("[a-z]{3}", "[a-z]{1,8}", "[ -~]{0,30}").prop_map(|(lang, desc, text)| {
            let l = lang.as_bytes();
            Frame {
                id: "COMM",
                unsynced: false,
                body: comm([l[0], l[1], l[2]], &format!("x-{desc}"), &text),
            }
        }),
    ]
}

#[derive(Debug, Clone)]
struct TagSpec {
    major: u8,
    tag_unsync: bool,
    frames: Vec<Frame>,
    /// An existing target Comment (language `eng`, empty description).
    existing_comment: Option<String>,
    comment_at: usize,
    padding: usize,
}

fn tag_strategy() -> impl Strategy<Value = TagSpec> {
    (
        prop_oneof![Just(3u8), Just(4u8)],
        any::<bool>(),
        prop::collection::vec(frame_strategy(), 0..6),
        prop::option::of("[ -~]{0,40}"),
        0usize..8,
        prop_oneof![Just(0usize), 0usize..3000],
    )
        .prop_map(
            |(major, tag_unsync, frames, existing_comment, comment_at, padding)| TagSpec {
                major,
                tag_unsync: tag_unsync && major == 3,
                frames,
                existing_comment,
                comment_at,
                padding,
            },
        )
}

fn build_tag(spec: &TagSpec) -> Vec<u8> {
    let mut frames: Vec<Frame> = spec.frames.clone();
    if let Some(text) = &spec.existing_comment {
        let at = spec.comment_at.min(frames.len());
        frames.insert(
            at,
            Frame {
                id: "COMM",
                unsynced: false,
                body: comm(*b"eng", "", text),
            },
        );
    }
    let mut body = Vec::new();
    for f in &frames {
        let (flags, stored) = if spec.major == 4 && f.unsynced {
            // Data length indicator, then the unsynchronised body.
            let mut stored = synchsafe(f.body.len()).to_vec();
            stored.extend(unsync(&f.body));
            (0x0003u16, stored)
        } else {
            (0u16, f.body.clone())
        };
        body.extend_from_slice(f.id.as_bytes());
        if spec.major == 4 {
            body.extend_from_slice(&synchsafe(stored.len()));
        } else {
            body.extend_from_slice(&u32::try_from(stored.len()).unwrap().to_be_bytes());
        }
        body.extend_from_slice(&flags.to_be_bytes());
        body.extend_from_slice(&stored);
    }
    body.resize(body.len() + spec.padding, 0);
    let mut flags = 0u8;
    if spec.tag_unsync {
        body = unsync(&body);
        flags |= 0x80;
    }
    let mut tag = b"ID3".to_vec();
    tag.extend_from_slice(&[spec.major, 0, flags]);
    tag.extend_from_slice(&synchsafe(body.len()));
    tag.extend(body);
    tag
}

fn mpeg_frames(count: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..count {
        let mut frame = vec![0u8; 417];
        frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
        frame[200] = u8::try_from(i % 251).unwrap();
        out.extend_from_slice(&frame);
    }
    out
}

fn comment_strategy() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        1 => Just(None),
        // Printable ASCII, accents, symbols and emoji, with and without edges.
        6 => "[ -~éÉ♯🎧\n]{0,120}".prop_map(Some),
    ]
}

/// A length as the 32-bit size field these formats store.
fn len32(len: usize) -> u32 {
    u32::try_from(len).unwrap()
}

/// A file offset as a slice index.
fn at(offset: u64) -> usize {
    usize::try_from(offset).unwrap()
}

fn expected(comment: Option<&str>) -> Option<String> {
    comment.filter(|t| !t.trim().is_empty()).map(str::to_owned)
}

fn roots() -> ProtectedRoots {
    ProtectedRoots::none()
}

/// Runs `write_comment` and checks the properties shared by every container.
/// Returns the layouts before and after, with the bytes.
fn write_and_check(
    path: &Path,
    container: Container,
    comment: Option<&str>,
) -> Result<(Layout, Layout, Vec<u8>, Vec<u8>), TestCaseError> {
    let before_bytes = fs::read(path).unwrap();
    let before_layout = raw::inspect(path, container).map_err(|e| {
        TestCaseError::fail(format!("generator built a file the walker refuses: {e}"))
    })?;
    let before_hash = hash_payload(path).map(|h| h.hash);
    let outcome = write_comment(&roots(), path, comment);
    let outcome = outcome.map_err(|e| TestCaseError::fail(format!("write failed: {e}")))?;
    let after_bytes = fs::read(path).unwrap();
    if matches!(outcome, WriteOutcome::Unchanged) {
        prop_assert_eq!(
            &before_bytes,
            &after_bytes,
            "Unchanged must not touch bytes"
        );
    }
    let after_layout = raw::inspect(path, container)
        .map_err(|e| TestCaseError::fail(format!("walker refuses the written file: {e}")))?;
    let after_hash = hash_payload(path).map(|h| h.hash);
    prop_assert_eq!(
        before_hash.as_ref().ok(),
        after_hash.as_ref().ok(),
        "audio payload hash changed"
    );
    prop_assert_eq!(
        read_metadata(path).unwrap().tags.comment,
        expected(comment),
        "comment did not read back"
    );
    // Bytes after the audio are untouched.
    prop_assert_eq!(
        &before_bytes[at(before_layout.trailer.start)..],
        &after_bytes[at(after_layout.trailer.start)..],
        "trailer changed"
    );
    prop_assert_eq!(
        &before_bytes[at(before_layout.payload.start)..at(before_layout.payload.end)],
        &after_bytes[at(after_layout.payload.start)..at(after_layout.payload.end)],
        "payload bytes changed"
    );
    Ok((before_layout, after_layout, before_bytes, after_bytes))
}

fn is_target_comm(f: &raw::RawFrame) -> bool {
    f.comment()
        .is_some_and(|(key, _)| key == raw::CommentKey::default_target())
}

fn non_target(frames: &[raw::RawFrame]) -> Vec<&raw::RawFrame> {
    frames.iter().filter(|f| !is_target_comm(f)).collect()
}

// ---------- MP3 ----------

proptest! {
    #![proptest_config(config(64))]

    #[test]
    fn mp3_comment_write_preserves_everything_else(
        spec in tag_strategy(),
        comment in comment_strategy(),
        trailer in prop::collection::vec(any::<u8>(), 0..2).prop_map(|v| if v.is_empty() { vec![] } else { let mut t = b"TAG".to_vec(); t.resize(128, 0x20); t }),
    ) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.mp3");
        let mut bytes = build_tag(&spec);
        bytes.extend(mpeg_frames(40));
        bytes.extend(&trailer);
        fs::write(&path, &bytes).unwrap();
        let (b, a, _, _) = write_and_check(&path, Container::Mp3, comment.as_deref())?;
        let (bt, at) = (b.id3v2.unwrap(), a.id3v2.unwrap());
        prop_assert_eq!(bt.major, at.major, "ID3 version changed");
        let before = non_target(&bt.frames);
        let after = non_target(&at.frames);
        prop_assert_eq!(before, after, "an untouched frame changed");
    }
}

// ---------- FLAC ----------

fn base_flac() -> &'static Vec<u8> {
    static BASE: OnceLock<Vec<u8>> = OnceLock::new();
    BASE.get_or_init(|| {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("base.flac");
        let signal = Signal {
            seconds: 0.5,
            ..Signal::noise(18_000.0)
        };
        write_fixture(&path, &signal, Fixture::Flac { bits: 16 }).unwrap();
        fs::read(path).unwrap()
    })
}

#[derive(Debug, Clone)]
struct FlacSpec {
    /// (kind, body) blocks between STREAMINFO and the audio.
    extra: Vec<(u8, Vec<u8>)>,
    entries: Option<Vec<String>>,
    comment_at: usize,
}

fn flac_strategy() -> impl Strategy<Value = FlacSpec> {
    (
        prop::collection::vec(
            prop_oneof![
                (0usize..4000).prop_map(|n| (1u8, vec![0u8; n])), // PADDING
                tricky_bytes(300).prop_map(|b| (2u8, [b"abcd".to_vec(), b].concat())), // APPLICATION
                (0usize..5).prop_map(|n| (3u8, vec![0xFFu8; n * 18])),                 // SEEKTABLE
            ],
            0..5,
        ),
        prop::option::of(prop::collection::vec("[A-Z]{1,8}=[ -~é]{0,30}", 0..5)),
        0usize..6,
    )
        .prop_map(|(extra, entries, comment_at)| FlacSpec {
            extra,
            entries,
            comment_at,
        })
}

fn build_flac(spec: &FlacSpec) -> Vec<u8> {
    let base = base_flac();
    // The base file is "fLaC", STREAMINFO (34 bytes), maybe more, then audio.
    let probe = TempDir::new().unwrap();
    let p = probe.path().join("p.flac");
    fs::write(&p, base).unwrap();
    let layout = raw::inspect(&p, Container::Flac).unwrap();
    let flac = layout.flac.unwrap();
    let audio = &base[at(flac.audio_start)..];
    let mut blocks: Vec<(u8, Vec<u8>)> = vec![(0, flac.blocks[0].body.clone())];
    blocks.extend(spec.extra.iter().cloned());
    if let Some(entries) = &spec.entries {
        let mut body = Vec::new();
        let vendor = b"proptest";
        body.extend(len32(vendor.len()).to_le_bytes());
        body.extend(vendor);
        body.extend(len32(entries.len()).to_le_bytes());
        for e in entries {
            body.extend(len32(e.len()).to_le_bytes());
            body.extend(e.as_bytes());
        }
        let at = 1 + spec.comment_at.min(blocks.len() - 1);
        blocks.insert(at, (4, body));
    }
    let mut out = b"fLaC".to_vec();
    let n = blocks.len();
    for (i, (kind, body)) in blocks.iter().enumerate() {
        let last = if i + 1 == n { 0x80 } else { 0 };
        out.push(kind | last);
        out.extend(&len32(body.len()).to_be_bytes()[1..]);
        out.extend(body);
    }
    out.extend(audio);
    out
}

proptest! {
    #![proptest_config(config(48))]

    #[test]
    fn flac_comment_write_preserves_everything_else(
        spec in flac_strategy(),
        comment in comment_strategy(),
    ) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.flac");
        fs::write(&path, build_flac(&spec)).unwrap();
        let (b, a, _, _) = write_and_check(&path, Container::Flac, comment.as_deref())?;
        let keep = |blocks: &[raw::FlacBlock]| {
            blocks.iter().filter(|x| x.kind != 1 && x.kind != 4).cloned().collect::<Vec<_>>()
        };
        prop_assert_eq!(keep(&b.flac.as_ref().unwrap().blocks), keep(&a.flac.as_ref().unwrap().blocks));
        // Other Vorbis fields survive.
        let other = |l: &Layout| {
            l.flac.as_ref().unwrap().vorbis_comment().unwrap().map(|v| {
                v.entries.into_iter()
                    .filter(|e| !raw::VorbisComment::is_comment_entry(e))
                    .collect::<Vec<_>>()
            })
        };
        let (ob, oa) = (other(&b), other(&a));
        if ob.is_some() { prop_assert_eq!(ob, oa, "another Vorbis field changed"); }
    }
}

// ---------- WAV and AIFF ----------

type Chunks = Vec<([u8; 4], Vec<u8>)>;

fn base_iff(aiff: bool) -> &'static Chunks {
    static WAV: OnceLock<Chunks> = OnceLock::new();
    static AIFF: OnceLock<Chunks> = OnceLock::new();
    let cell = if aiff { &AIFF } else { &WAV };
    cell.get_or_init(|| {
        let dir = TempDir::new().unwrap();
        let name = if aiff { "b.aiff" } else { "b.wav" };
        let path = dir.path().join(name);
        let signal = Signal {
            seconds: 0.3,
            ..Signal::noise(18_000.0)
        };
        let fixture = if aiff {
            Fixture::Aiff { bits: 16 }
        } else {
            Fixture::Wav { bits: 16 }
        };
        write_fixture(&path, &signal, fixture).unwrap();
        let bytes = fs::read(&path).unwrap();
        let layout = raw::inspect(
            &path,
            if aiff {
                Container::Aiff
            } else {
                Container::Wav
            },
        )
        .unwrap();
        layout
            .iff
            .unwrap()
            .chunks
            .iter()
            .map(|c| (c.id, bytes[at(c.data.start)..at(c.data.end)].to_vec()))
            .collect()
    })
}

#[derive(Debug, Clone)]
struct IffSpec {
    aiff: bool,
    /// (slot, id, body): inserted before base chunk `slot`.
    extra: Vec<(usize, [u8; 4], Vec<u8>)>,
    /// (slot, tag): ID3 chunks. Up to two.
    id3: Vec<(usize, TagSpec)>,
    trailing: Vec<u8>,
}

fn iff_strategy() -> impl Strategy<Value = IffSpec> {
    (
        any::<bool>(),
        prop::collection::vec(
            (
                0usize..4,
                prop_oneof![
                    Just(*b"LIST"),
                    Just(*b"junk"),
                    Just(*b"bext"),
                    Just(*b"zzzz")
                ],
                tricky_bytes(200),
            ),
            0..3,
        ),
        prop::collection::vec(
            (
                0usize..4,
                tag_strategy().prop_map(|mut t| {
                    t.tag_unsync = false;
                    t
                }),
            ),
            0..3,
        ),
        prop::collection::vec(any::<u8>(), 0..3),
    )
        .prop_map(|(aiff, extra, id3, trailing)| IffSpec {
            aiff,
            extra,
            id3,
            trailing,
        })
}

fn build_iff(spec: &IffSpec) -> Vec<u8> {
    let base = base_iff(spec.aiff);
    let mut chunks: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let mut id3_seen = 0;
    for slot in 0..=base.len() {
        for (s, id, body) in &spec.extra {
            if *s == slot {
                chunks.push((*id, body.clone()));
            }
        }
        for (s, tag) in &spec.id3 {
            if *s == slot && id3_seen < 2 {
                let id = if id3_seen == 0 { *b"ID3 " } else { *b"id3 " };
                chunks.push((id, build_tag(tag)));
                id3_seen += 1;
            }
        }
        if slot < base.len() {
            chunks.push(base[slot].clone());
        }
    }
    let big = spec.aiff;
    let mut body = if spec.aiff { b"AIFF" } else { b"WAVE" }.to_vec();
    for (id, data) in &chunks {
        body.extend(id);
        let len = len32(data.len());
        body.extend(if big {
            len.to_be_bytes()
        } else {
            len.to_le_bytes()
        });
        body.extend(data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = if spec.aiff {
        b"FORM".to_vec()
    } else {
        b"RIFF".to_vec()
    };
    let total = len32(body.len());
    out.extend(if big {
        total.to_be_bytes()
    } else {
        total.to_le_bytes()
    });
    out.extend(body);
    out.extend(&spec.trailing);
    out
}

proptest! {
    #![proptest_config(config(48))]

    #[test]
    fn iff_comment_write_preserves_everything_else(
        spec in iff_strategy(),
        comment in comment_strategy(),
    ) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(if spec.aiff { "a.aiff" } else { "a.wav" });
        fs::write(&path, build_iff(&spec)).unwrap();
        let container = if spec.aiff { Container::Aiff } else { Container::Wav };
        let (b, a, bb, ab) = write_and_check(&path, container, comment.as_deref())?;
        // Every non-ID3 chunk is byte-identical, in order.
        let chunks = |l: &Layout, bytes: &[u8]| {
            l.iff.as_ref().unwrap().chunks.iter().filter(|c| !c.is_id3())
                .map(|c| (c.id, bytes[at(c.data.start)..at(c.data.end)].to_vec()))
                .collect::<Vec<_>>()
        };
        prop_assert_eq!(chunks(&b, &bb), chunks(&a, &ab), "a non-ID3 chunk changed");
        // Container sizes still add up: the form chunk ends where the walker says.
        prop_assert_eq!(a.iff.as_ref().unwrap().end + spec.trailing.len() as u64, ab.len() as u64);
        // Other frames in each ID3 chunk survive.
        for (tb, ta) in [(&b.id3v2, &a.id3v2), (&b.second_id3v2, &a.second_id3v2)] {
            if let (Some(tb), Some(ta)) = (tb, ta) {
                prop_assert_eq!(non_target(&tb.frames), non_target(&ta.frames));
            }
        }
    }
}

// ---------- Mutation: the walkers and writer on damaged files ----------

proptest! {
    #![proptest_config(config(64))]

    /// Flip bytes in the first 600 bytes of a valid file. Whatever the walker
    /// and writer decide, they must not panic, and a write that succeeds must
    /// leave the payload hash alone.
    #[test]
    fn damaged_files_never_panic_and_never_change_audio(
        which in 0usize..3,
        flips in prop::collection::vec((0usize..600, any::<u8>()), 1..6),
        comment in comment_strategy(),
    ) {
        let dir = TempDir::new().unwrap();
        let (name, container, mut bytes) = match which {
            0 => ("a.mp3", Container::Mp3, {
                let spec = TagSpec { major: 4, tag_unsync: false, frames: vec![
                    Frame { id: "GEOB", unsynced: true, body: vec![0xFF, 0xE0, 0, 1] },
                    Frame { id: "TIT2", unsynced: false, body: b"\x03T".to_vec() }],
                    existing_comment: Some("hi".into()), comment_at: 1, padding: 200 };
                let mut b = build_tag(&spec); b.extend(mpeg_frames(20)); b }),
            1 => ("a.flac", Container::Flac, build_flac(&FlacSpec {
                extra: vec![(2, b"abcdxyz".to_vec()), (1, vec![0; 300])],
                entries: Some(vec!["COMMENT=old".into(), "ARTIST=x".into()]), comment_at: 0 })),
            _ => ("a.wav", Container::Wav, build_iff(&IffSpec { aiff: false,
                extra: vec![(0, *b"LIST", vec![1, 2, 3])],
                id3: vec![(0, TagSpec { major: 3, tag_unsync: false, frames: vec![], existing_comment: Some("c".into()), comment_at: 0, padding: 50 })],
                trailing: vec![] })),
        };
        for (at, v) in flips { let at = at % bytes.len(); bytes[at] ^= v | 1; }
        let path = dir.path().join(name);
        fs::write(&path, &bytes).unwrap();
        let _ = raw::inspect(&path, container);
        let before = hash_payload(&path).map(|h| h.hash);
        if write_comment(&roots(), &path, comment.as_deref()).is_ok() {
            let after = hash_payload(&path).map(|h| h.hash);
            if let (Ok(b), Ok(a)) = (before, after) {
                prop_assert_eq!(b, a, "audio payload hash changed on a damaged file");
            }
        }
    }
}
