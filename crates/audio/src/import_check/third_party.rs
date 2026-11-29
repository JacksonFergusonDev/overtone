//! What the checker reports for real-world files from other projects' test
//! suites (see `tests/fixtures/third_party/README.md` for sources and
//! licenses). Each file either produces exactly the findings listed or none,
//! and the comment says why that is the right answer.
//!
//! Most Mutagen files are the first few KB of a longer file, so findings
//! about a cut-off end (a frame cut short, audio shorter than the header
//! says) describe the fixture, not the original recording.

use std::path::Path;

use overtone_model::ImportIssue;
use overtone_model::ImportIssue::{
    AmbiguousFirstFrame, ApeTag, BadFlacMetadata, BadSeekTable, DamagedTag, JunkBeforeAudio,
    LengthMismatch, LyricsTag, RepeatedTags, TagBeforeFlac, TrailingJunk, Truncated, Unreadable,
    UnusualFormat, UnusualTag, WrongExtension,
};

use super::check_file;

const THIRD_PARTY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/third_party");

/// The issues found in `project/name`, sorted by name.
fn found(project: &str, name: &str) -> Vec<&'static str> {
    let path = Path::new(THIRD_PARTY).join(project).join(name);
    let mut issues: Vec<&'static str> = check_file(&path)
        .expect("check")
        .into_iter()
        .map(|f| f.issue.as_str())
        .collect();
    issues.sort_unstable();
    issues
}

fn expect(project: &str, name: &str, expected: &[ImportIssue]) {
    let mut want: Vec<&str> = expected.iter().map(|i| i.as_str()).collect();
    want.sort_unstable();
    assert_eq!(found(project, name), want, "{project}/{name}");
}

#[test]
fn mutagen_mp3_files() {
    let m = "mutagen";
    // Nothing at all: no bytes to read.
    expect(m, "emptyfile.mp3", &[Unreadable]);
    // Unknown ID3v2.3 frame types that sit well inside the tag; the audio
    // after it is whole frames. A tolerant parser's regression file, and a
    // strict reader has nothing to object to either.
    expect(m, "97-unknown-23-update.mp3", &[]);
    // A spec-conformant ID3v2.4 tag with a footer after the audio is
    // stripped as a tag, like an ID3v1 or APE tag, so it isn't junk.
    expect(m, "audacious-trailing-id32-id31.mp3", &[]);
    // The same layout with an APEv2 tag, in 16 kHz MPEG-2 audio.
    expect(
        m,
        "audacious-trailing-id32-apev2.mp3",
        &[ApeTag, UnusualFormat],
    );
    // An APEv2 tag and a Lyrics3v2 tag at the end, and an Info frame that
    // the 1211 bytes after the tag don't chain into.
    expect(
        m,
        "apev2-lyricsv2.mp3",
        &[JunkBeforeAudio, ApeTag, LyricsTag],
    );
    // MPEG-2 and MPEG-2.5 files DJ apps don't expect.
    expect(m, "silence-44-s-mpeg2.mp3", &[UnusualFormat]);
    expect(m, "silence-44-s-mpeg25.mp3", &[UnusualFormat]);
    expect(m, "lame397v9short.mp3", &[UnusualFormat]);
    // Short files encoded with LAME: four frames, and a LAME header that
    // agrees with them. Only the frame count is unusual.
    expect(m, "lame.mp3", &[UnusualFormat]);
    expect(m, "lame-peak.mp3", &[UnusualFormat]);
    // One frame after an ID3v2.2 tag.
    expect(m, "too-short.mp3", &[UnusualFormat]);
    // The Xing header's frame count is too small for the frames that follow
    // it, which is what makes the file "bad".
    expect(
        m,
        "bad-xing.mp3",
        &[LengthMismatch, UnusualFormat, TrailingJunk],
    );
    // 8 KB slices that end in the middle of a frame.
    expect(m, "xing.mp3", &[TrailingJunk]);
    expect(m, "vbri.mp3", &[Truncated, TrailingJunk]);
    // The tag takes most of the 2 KB, so the Xing frame count (3:08)
    // promises far more audio than is present. The bad POPM body inside the
    // tag isn't inspected: its frame size is consistent.
    expect(
        m,
        "bad-POPM-frame.mp3",
        &[Truncated, UnusualFormat, TrailingJunk],
    );
    expect(m, "id3v1v2-combined.mp3", &[UnusualFormat, TrailingJunk]);
}

#[test]
fn mutagen_flac_files() {
    let m = "mutagen";
    // The first block isn't STREAMINFO.
    expect(m, "106-invalid-streaminfo.flac", &[Unreadable]);
    // A picture block whose declared size is shorter than its fields, in a
    // file cut off inside its metadata.
    expect(
        m,
        "106-short-picture-block-size.flac",
        &[Truncated, BadFlacMetadata],
    );
    // 512 bytes of metadata with no frame where the metadata ends.
    expect(m, "52-overwritten-metadata.flac", &[Unreadable]);
    // A Vorbis comment claiming far more bytes than the 86-byte file holds
    // (the case that made one parser allocate gigabytes). The check must
    // answer without reading that much.
    expect(m, "ooming-header.flac", &[DamagedTag, Unreadable]);
    // Slices of long recordings: STREAMINFO and the seek table describe the
    // whole file, which the slice no longer has.
    expect(m, "variable-block.flac", &[Truncated]);
    expect(m, "flac_application.flac", &[BadSeekTable]);
}

#[test]
fn mutagen_other_files() {
    let m = "mutagen";
    // AIFF with an ID3 chunk: well formed.
    expect(m, "with-id3.aif", &[]);
    // An MP4 cut off inside its mdat atom.
    expect(m, "truncated-64bit.mp4", &[Truncated]);
    // 85 bytes of QuickTime atoms that start with a 64-bit-size atom rather
    // than ftyp, which isn't recognised as MP4.
    expect(m, "64bit.mp4", &[Unreadable]);
}

#[test]
fn libflac_files() {
    let l = "libflac";
    // libFLAC's own metadata test inputs: seek tables, a cue sheet, Vorbis
    // comments, application and unknown blocks, padding, and pictures, all
    // legal. The legality checks must not object to any of them.
    for name in [
        "input-SCPAP.flac",
        "input-SCVA.flac",
        "input-SCVAUP.flac",
        "input-SCVPAP.flac",
        "input-SVAUP.flac",
        "input-VA.flac",
    ] {
        expect(l, name, &[]);
    }
    // Well-formed PCM WAV, BWF, and AIFF files with foreign metadata chunks.
    expect(l, "24bit-WaveFmtPCM.wav", &[]);
    expect(l, "AIFF-ID3.aiff", &[]);
    expect(l, "AIFF-C-sowt-tag.aifc", &[]);
    expect(l, "AIFF-C-sowt-compression-type-name.aifc", &[]);
    // 8-bit samples, which DJ apps don't read.
    expect(l, "BWF-WaveFmtEx.wav", &[UnusualFormat]);
}

/// The checker reads untrusted files when a library is scanned, so no cut
/// or damaged copy of a real file may panic it or make it read without
/// bound.
#[test]
fn damaged_copies_of_real_files_never_panic() {
    let dir = tempfile::TempDir::new().expect("dir");
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for project in ["mutagen", "libflac", "lofty", "taglib"] {
        for entry in std::fs::read_dir(Path::new(THIRD_PARTY).join(project)).expect("dir") {
            let path = entry.expect("entry").path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !overtone_model::is_audio_extension(ext) {
                continue;
            }
            let bytes = std::fs::read(&path).expect("read");
            let copy = dir.path().join(format!("copy.{ext}"));
            for round in 0..24 {
                let mut damaged = bytes.clone();
                if round % 2 == 0 {
                    let cut = usize::try_from(next()).unwrap_or(0) % (bytes.len() + 1);
                    damaged.truncate(cut);
                } else if !damaged.is_empty() {
                    for _ in 0..8 {
                        let at = usize::try_from(next()).unwrap_or(0) % damaged.len();
                        damaged[at] = u8::try_from(next() & 0xFF).unwrap_or(0);
                    }
                }
                std::fs::write(&copy, &damaged).expect("write");
                let _ = check_file(&copy);
            }
        }
    }
}

#[test]
fn lofty_files() {
    let l = "lofty";
    // 417 zero bytes, then frames. Zeros before the first frame are padding,
    // not junk, so nothing is reported beyond the file being only a few
    // frames long.
    expect(l, "junk.mp3", &[UnusualFormat]);
    // Four spaces between the ID3v2.3 tag and the first frame.
    // Written by FFmpeg, so its first frame is a Lavf Info frame.
    expect(
        l,
        "junk_between_id3_and_mp3.mp3",
        &[JunkBeforeAudio, UnusualFormat, AmbiguousFirstFrame],
    );
    let found = check_file(
        &Path::new(THIRD_PARTY)
            .join(l)
            .join("junk_between_id3_and_mp3.mp3"),
    )
    .expect("check");
    let junk = found
        .iter()
        .find(|f| f.issue == JunkBeforeAudio)
        .expect("junk");
    assert!(junk.repairable && junk.detail.contains("4 bytes"));
    // Two ID3v2 tags back to back.
    expect(
        l,
        "issue_87_duplicate_id3v2.mp3",
        &[RepeatedTags, AmbiguousFirstFrame],
    );
    // A large tag padding followed by four frames.
    expect(l, "rev_frame_sync_search.mp3", &[UnusualFormat]);
    // Lyrics3v2 can be stripped by byte range; Lyrics3v1 has no length and
    // so can't.
    expect(l, "lyrics3v2.mp3", &[LyricsTag, AmbiguousFirstFrame]);
    expect(l, "lyrics3.mp3", &[LyricsTag, AmbiguousFirstFrame]);
    let v1 = check_file(&Path::new(THIRD_PARTY).join(l).join("lyrics3.mp3")).expect("check");
    assert!(
        !v1.iter()
            .find(|f| f.issue == LyricsTag)
            .expect("lyrics")
            .repairable
    );
    // An ID3v2.4 tag in front of fLaC.
    expect(l, "flac_with_id3v2.flac", &[TagBeforeFlac]);
    // Two VORBIS_COMMENT blocks: Caution, since libFLAC tolerates it.
    expect(l, "two_vorbis_comments.flac", &[UnusualTag]);
    assert_eq!(
        UnusualTag.severity(),
        overtone_model::ImportSeverity::Caution
    );
    // Only the tags of an M4A, with no mdat atom (the file was cut down to
    // its metadata).
    expect(l, "ilst_trailing_padding.m4a", &[Unreadable]);
}

#[test]
fn taglib_files() {
    let t = "taglib";
    // Junk with false MPEG sync patterns in front of real frames. The
    // checker finds the real first frame (327, 374 or 969 bytes in) and
    // reports the junk, not a bad stream.
    expect(t, "invalid-frames1.mp3", &[JunkBeforeAudio]);
    expect(
        t,
        "invalid-frames3.mp3",
        &[JunkBeforeAudio, UnusualFormat, TrailingJunk],
    );
    // A known weakness: the junk before the real frames in this file
    // contains a run that parses as raw AAC (ADTS), and the first-frame
    // finder (shared with the payload hash, so not changed here) takes it
    // for the stream. The result is a wrong-extension finding instead of
    // junk before an MP3.
    expect(t, "invalid-frames2.mp3", &[WrongExtension, UnusualFormat]);
    // 2255 bytes of random data before the audio, a header promising 31
    // minutes, and bytes after the last frame.
    expect(
        t,
        "garbage.mp3",
        &[JunkBeforeAudio, Truncated, TrailingJunk],
    );
    // Tags that claim more bytes than the file has.
    for name in [
        "w000.mp3",
        "excessive_alloc.mp3",
        "compressed_id3_frame.mp3",
        "compressed_id3_frame_invalid.mp3",
    ] {
        expect(t, name, &[Unreadable]);
    }
    // Only an ID3v2.4 tag with an extended header, no audio.
    expect(t, "extended-header.mp3", &[Unreadable]);
    // Two ID3v2 tags, then five frames.
    expect(t, "duplicate_id3v2.mp3", &[RepeatedTags, UnusualFormat]);
    // A VBRI header promising 3:42 in an 8 KB slice that ends mid-frame.
    expect(t, "rare_frames.mp3", &[Truncated, TrailingJunk]);
    // No VBR header and clean frames.
    expect(t, "bladeenc.mp3", &[]);
    // A real FLAC whose frames start with the same bits as an MPEG sync:
    // still FLAC, nothing to report.
    expect(t, "mpeg-sync-flac.flac", &[]);
    // Valid but unusual FLACs: a seek table with no points, and a padding
    // block of zero bytes. The empty seek table isn't a "bad" one.
    expect(t, "zero-sized-padding.flac", &[]);
    expect(t, "empty-seektable.flac", &[Truncated]);
    // MPEG audio in a WAV wrapper is reported as the wrong kind of file,
    // as the WAV check does for format tag 0x55, and the file ends inside
    // a trailing chunk.
    expect(t, "mpeg-in-wave.wav", &[WrongExtension, Truncated]);
    // Fuzz-found files: chunks that are too short, impossible, odd sized,
    // or empty.
    expect(t, "segfault.wav", &[Unreadable]);
    expect(t, "segfault.aif", &[Unreadable]);
    expect(t, "invalid-chunk.wav", &[Unreadable]);
    expect(t, "zero-size-chunk.wav", &[]);
    expect(t, "noise_odd.aif", &[]);
    // MPEG Layer I or II audio under an AIFF name.
    expect(t, "excessive_alloc.aif", &[WrongExtension, UnusualFormat]);
    // A QuickTime file that starts with a moov atom, not ftyp.
    expect(t, "64bit.mp4", &[Unreadable]);
}

#[test]
fn reads_id3_tags_that_hold_no_audio() {
    // These files are only ID3v2 tags, so the file check calls them
    // unreadable; the tag walker still reads them.
    let tag = |project: &str, name: &str| {
        let mut out = super::Findings::default();
        let bytes = std::fs::read(Path::new(THIRD_PARTY).join(project).join(name)).expect("read");
        super::id3::inspect_leading(&bytes, &mut out);
        out.0.into_iter().map(|f| f.issue).collect::<Vec<_>>()
    };
    // The extended header flag.
    assert_eq!(tag("taglib", "extended-header.mp3"), [UnusualTag]);
    // A zlib-compressed frame, in a tag that is cut off after it.
    assert!(tag("taglib", "compressed_id3_frame.mp3").contains(&UnusualTag));
}

#[test]
fn mixxx_junk_with_false_syncs_before_the_audio() {
    // 1036 bytes of garbage with many false MPEG sync patterns, then
    // 320 kbps frames, cut after 12 whole frames. The false syncs must not
    // be taken for the stream or for a free-format bitrate.
    let source = Path::new(THIRD_PARTY).join("mixxx/free_mode_garbage_head.mp3");
    let found = check_file(&source).expect("check");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].issue, JunkBeforeAudio);
    assert!(found[0].repairable);
    assert!(
        found[0].detail.contains("1036 bytes"),
        "{}",
        found[0].detail
    );

    let dir = tempfile::TempDir::new().expect("dir");
    let copy = dir.path().join("a.mp3");
    std::fs::copy(&source, &copy).expect("copy");
    let plan = super::repair::plan_repair(&copy)
        .expect("plan")
        .expect("repairable");
    super::repair::write_repair(&overtone_fs::ProtectedRoots::none(), &plan).expect("repair");
    assert_eq!(check_file(Path::new(&plan.output)).expect("check"), []);
}
