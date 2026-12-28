//! Reads the LAME extension tag from an MP3 file's first Xing/Info frame.
//!
//! LAME writes its own lowpass filter frequency (in 100 Hz steps, byte 10 of
//! the 36-byte LAME tag) alongside the encoder version, VBR method, and a
//! CRC-16/ARC checksum over the frame up to the tag CRC. When an MP3 carries
//! a verified LAME tag declaring a 19.6 to 22.1 kHz lowpass (such as LAME V0
//! or 320 kbps CBR), the verdict rules know the encoder's actual filter
//! ceiling rather than falling back to a conservative bitrate table.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::hash::mpeg::{MpegHeader, parse_mpeg_header};
use crate::hash::tag_blocks::id3v2_len;

/// Maximum bytes scanned after any leading ID3v2 tags to find the first MPEG frame.
const SCAN_BYTES: usize = 16_384;
/// Maximum consecutive leading ID3v2 tags skipped before scanning for audio frames.
const MAX_ID3V2_TAGS: usize = 8;
/// Minimum plausible MPEG Layer III lowpass value we accept from a LAME tag.
const MIN_LOWPASS_HZ: u32 = 4_000;
/// Maximum plausible lowpass value (25.5 kHz, the u8 * 100 ceiling).
const MAX_LOWPASS_HZ: u32 = 25_500;

/// Encoder details parsed from a LAME (or Lavc/Lavf) Info/Xing extension tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LameHeader {
    /// Encoder tag prefix, trimmed of trailing NULs and spaces (e.g. `"LAME4.1"`).
    pub encoder: String,
    /// VBR method nibble from byte 9 of the LAME tag (1 = CBR, 2 = ABR, 3..=5 = VBR).
    pub vbr_method: u8,
    /// Declared lowpass filter frequency in Hz (`tag[10] * 100`), when verified
    /// by a non-zero CRC-16/ARC checksum and within plausible bounds.
    pub lowpass_hz: Option<u32>,
}

/// Reads the LAME tag from `path`, returning `None` for non-MP3 files, files
/// without a Xing/Info LAME extension, or tags whose CRC fails.
pub fn read(path: &Path) -> Option<LameHeader> {
    let mut file = File::open(path).ok()?;
    let mut start = 0u64;
    let mut head = [0u8; 10];
    for _ in 0..MAX_ID3V2_TAGS {
        file.seek(SeekFrom::Start(start)).ok()?;
        if file.read_exact(&mut head).is_err() {
            return None;
        }
        let Some(tag_len) = id3v2_len(&head) else {
            break;
        };
        start = start.checked_add(tag_len)?;
    }

    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = vec![0u8; SCAN_BYTES];
    let n = read_up_to(&mut file, &mut buf)?;
    parse_first_frame(&buf[..n])
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> Option<usize> {
    let mut total = 0;
    while total < buf.len() {
        match file.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(total)
}

/// Finds the first valid MPEG Layer III frame in `bytes` and parses its
/// Xing/Info LAME extension, if present.
pub(crate) fn parse_first_frame(bytes: &[u8]) -> Option<LameHeader> {
    let mut i = 0;
    let mut skipped_tags = 0;
    while i + 4 <= bytes.len() {
        if skipped_tags < MAX_ID3V2_TAGS
            && let Some(tag_len) = id3v2_len(&bytes[i..])
        {
            skipped_tags += 1;
            let step = usize::try_from(tag_len).unwrap_or(bytes.len());
            i = i.saturating_add(step);
            continue;
        }
        if bytes[i] == 0xFF
            && bytes[i + 1] & 0xE0 == 0xE0
            && let Some(hdr) = parse_mpeg_header(&bytes[i..i + 4])
            && hdr.layer == 3
            && hdr.len >= 48
            && let Ok(frame_len) = usize::try_from(hdr.len)
            && i.checked_add(frame_len)
                .is_some_and(|end| end <= bytes.len())
        {
            let crc_bytes = if bytes[i + 1] & 1 == 0 { 2 } else { 0 };
            if let Some(lame) = parse_lame_in_frame(&bytes[i..i + frame_len], hdr, crc_bytes) {
                return Some(lame);
            }
            // Only stop on a non-Xing frame when the following bytes confirm
            // another matching frame from the same stream; otherwise `i` may
            // be a false syncword inside leading junk before the real Xing frame.
            let next_at = i + frame_len;
            if next_at + 4 <= bytes.len()
                && parse_mpeg_header(&bytes[next_at..next_at + 4])
                    .is_some_and(|next| hdr.same_stream(next))
            {
                return None;
            }
        }
        i += 1;
    }
    None
}

fn parse_lame_in_frame(frame: &[u8], hdr: MpegHeader, crc_bytes: usize) -> Option<LameHeader> {
    let xing = 4 + crc_bytes + hdr.side_info_len();
    let xing_id = frame.get(xing..xing + 4)?;
    if !matches!(xing_id, b"Xing" | b"Info") {
        return None;
    }
    let flags = u32::from_be_bytes(frame.get(xing + 4..xing + 8)?.try_into().ok()?);
    let mut at = xing + 8;
    for (bit, len) in [(1, 4), (2, 4), (4, 100), (8, 4)] {
        if flags & bit != 0 {
            at += len;
        }
    }
    let tag = frame.get(at..at + 36)?;
    if !matches!(&tag[..4], b"LAME" | b"Lavc" | b"Lavf") {
        return None;
    }
    // Verify the LAME tag CRC-16/ARC. A corrupt non-zero CRC rejects the whole
    // tag. When stored_crc == 0, never trust an unverified lowpass_hz (reject
    // unverified LAME tags outright; allow Lavc/Lavf with lowpass_hz = None).
    let stored_crc = u16::from_be_bytes([tag[34], tag[35]]);
    let crc_verified = if stored_crc != 0 {
        let computed = crate::import_check::mpeg::crc16(0, &frame[..at + 34]);
        if computed != stored_crc {
            return None;
        }
        true
    } else if &tag[..4] == b"LAME" {
        return None;
    } else {
        false
    };
    let encoder = String::from_utf8_lossy(&tag[..9])
        .trim_end_matches(['\0', ' '])
        .to_string();
    let vbr_method = tag[9] & 0x0F;
    let raw_lowpass = u32::from(tag[10]) * 100;
    let lowpass_hz = (crc_verified && (MIN_LOWPASS_HZ..=MAX_LOWPASS_HZ).contains(&raw_lowpass))
        .then_some(raw_lowpass);
    Some(LameHeader {
        encoder,
        vbr_method,
        lowpass_hz,
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    struct FrameSpec {
        header: [u8; 4],
        xing_magic: [u8; 4],
        flags: u32,
        encoder: [u8; 9],
        vbr_method: u8,
        lowpass_100hz: u8,
        crc_mode: CrcMode,
    }

    #[derive(Clone, Copy)]
    enum CrcMode {
        Valid,
        Corrupt,
        Zero,
    }

    fn build_lame_frame(spec: &FrameSpec) -> Vec<u8> {
        let hdr = parse_mpeg_header(&spec.header).expect("valid header");
        let crc_bytes = if spec.header[1] & 1 == 0 { 2 } else { 0 };
        let frame_len = usize::try_from(hdr.len).expect("frame_len");
        let mut frame = vec![0u8; frame_len];
        frame[..4].copy_from_slice(&spec.header);
        let xing = 4 + crc_bytes + hdr.side_info_len();
        frame[xing..xing + 4].copy_from_slice(&spec.xing_magic);
        frame[xing + 4..xing + 8].copy_from_slice(&spec.flags.to_be_bytes());
        let mut lame = xing + 8;
        for (bit, len) in [(1, 4), (2, 4), (4, 100), (8, 4)] {
            if spec.flags & bit != 0 {
                lame += len;
            }
        }
        frame[lame..lame + 9].copy_from_slice(&spec.encoder);
        frame[lame + 9] = spec.vbr_method;
        frame[lame + 10] = spec.lowpass_100hz;
        let crc = match spec.crc_mode {
            CrcMode::Valid => crate::import_check::mpeg::crc16(0, &frame[..lame + 34]),
            CrcMode::Corrupt => crate::import_check::mpeg::crc16(0, &frame[..lame + 34]) ^ 0x0001,
            CrcMode::Zero => 0,
        };
        frame[lame + 34..lame + 36].copy_from_slice(&crc.to_be_bytes());
        frame
    }

    fn synthetic_lame_frame(
        xing_magic: [u8; 4],
        encoder: [u8; 9],
        vbr_method: u8,
        lowpass_100hz: u8,
        crc_mode: CrcMode,
    ) -> Vec<u8> {
        build_lame_frame(&FrameSpec {
            // MPEG-1 Layer III, 128 kbps, 44.1 kHz, joint stereo -> 417 bytes, side_info = 32.
            header: [0xFF, 0xFB, 0x90, 0x64],
            xing_magic,
            flags: 3,
            encoder,
            vbr_method,
            lowpass_100hz,
            crc_mode,
        })
    }

    fn id3v2_tag(body_len: usize) -> Vec<u8> {
        let mut tag = Vec::with_capacity(10 + body_len);
        tag.extend_from_slice(b"ID3");
        tag.push(3); // v2.3
        tag.push(0);
        tag.push(0);
        tag.push(u8::try_from((body_len >> 21) & 0x7F).expect("syncsafe byte"));
        tag.push(u8::try_from((body_len >> 14) & 0x7F).expect("syncsafe byte"));
        tag.push(u8::try_from((body_len >> 7) & 0x7F).expect("syncsafe byte"));
        tag.push(u8::try_from(body_len & 0x7F).expect("syncsafe byte"));
        tag.resize(10 + body_len, 0);
        tag
    }

    #[test]
    fn parses_valid_lame_cbr_and_vbr_headers() {
        let cbr = synthetic_lame_frame(*b"Info", *b"LAME3.100", 1, 205, CrcMode::Valid);
        let parsed = parse_first_frame(&cbr).expect("cbr");
        assert_eq!(parsed.encoder, "LAME3.100");
        assert_eq!(parsed.vbr_method, 1);
        assert_eq!(parsed.lowpass_hz, Some(20_500));

        let vbr = synthetic_lame_frame(*b"Xing", *b"LAME4.1  ", 4, 221, CrcMode::Valid);
        let parsed = parse_first_frame(&vbr).expect("vbr");
        assert_eq!(parsed.encoder, "LAME4.1");
        assert_eq!(parsed.vbr_method, 4);
        assert_eq!(parsed.lowpass_hz, Some(22_100));
    }

    #[test]
    fn parses_mpeg1_mono_mpeg2_mpeg25_crc_and_toc_frames() {
        // MPEG-1 Layer III mono (side_info = 17), 128 kbps, 44.1 kHz -> 417 bytes.
        let m1_mono = build_lame_frame(&FrameSpec {
            header: [0xFF, 0xFB, 0x90, 0xC0],
            xing_magic: *b"Info",
            flags: 3,
            encoder: *b"LAME3.100",
            vbr_method: 1,
            lowpass_100hz: 195,
            crc_mode: CrcMode::Valid,
        });
        assert_eq!(
            parse_first_frame(&m1_mono).expect("m1 mono").lowpass_hz,
            Some(19_500)
        );

        // MPEG-2 Layer III mono (side_info = 9), 64 kbps, 22.05 kHz -> 208 bytes.
        let m2_mono = build_lame_frame(&FrameSpec {
            header: [0xFF, 0xF3, 0x80, 0xC0],
            xing_magic: *b"Xing",
            flags: 3,
            encoder: *b"LAME3.100",
            vbr_method: 4,
            lowpass_100hz: 105,
            crc_mode: CrcMode::Valid,
        });
        assert_eq!(
            parse_first_frame(&m2_mono).expect("m2 mono").lowpass_hz,
            Some(10_500)
        );

        // MPEG-2 Layer III stereo (side_info = 17), 64 kbps, 22.05 kHz -> 208 bytes.
        let m2_stereo = build_lame_frame(&FrameSpec {
            header: [0xFF, 0xF3, 0x80, 0x00],
            xing_magic: *b"Xing",
            flags: 3,
            encoder: *b"LAME3.100",
            vbr_method: 4,
            lowpass_100hz: 110,
            crc_mode: CrcMode::Valid,
        });
        assert_eq!(
            parse_first_frame(&m2_stereo).expect("m2 stereo").lowpass_hz,
            Some(11_000)
        );

        // MPEG-2.5 Layer III mono (side_info = 9), 64 kbps, 11.025 kHz -> 417 bytes.
        let m25_mono = build_lame_frame(&FrameSpec {
            header: [0xFF, 0xE3, 0x80, 0xC0],
            xing_magic: *b"Xing",
            flags: 3,
            encoder: *b"LAME3.100",
            vbr_method: 4,
            lowpass_100hz: 55,
            crc_mode: CrcMode::Valid,
        });
        assert_eq!(
            parse_first_frame(&m25_mono).expect("m25 mono").lowpass_hz,
            Some(5_500)
        );

        // CRC-protected MPEG-1 frame (crc_bytes = 2) with TOC (flags = 1|2|4|8 = 15).
        let crc_toc = build_lame_frame(&FrameSpec {
            header: [0xFF, 0xFA, 0x90, 0x64],
            xing_magic: *b"Xing",
            flags: 0x0F,
            encoder: *b"LAME4.1  ",
            vbr_method: 4,
            lowpass_100hz: 205,
            crc_mode: CrcMode::Valid,
        });
        assert_eq!(
            parse_first_frame(&crc_toc).expect("crc+toc").lowpass_hz,
            Some(20_500)
        );
    }

    #[test]
    fn rejects_corrupt_and_zero_crc_lame_and_checks_lowpass_bounds() {
        let bad = synthetic_lame_frame(*b"Info", *b"LAME3.100", 1, 205, CrcMode::Corrupt);
        assert_eq!(parse_first_frame(&bad), None);

        // Zero CRC on a LAME tag must not be trusted.
        let zero_lame = synthetic_lame_frame(*b"Info", *b"LAME3.100", 1, 205, CrcMode::Zero);
        assert_eq!(parse_first_frame(&zero_lame), None);

        // Zero CRC on Lavf is accepted as encoder metadata, but lowpass_hz is None.
        let zero_lavf = synthetic_lame_frame(*b"Info", *b"Lavf61.7 ", 1, 205, CrcMode::Zero);
        let parsed_lavf = parse_first_frame(&zero_lavf).expect("lavf");
        assert_eq!(parsed_lavf.encoder, "Lavf61.7");
        assert_eq!(parsed_lavf.lowpass_hz, None);

        // Lowpass bounds: 0 and < 40 (3.9 kHz) become None; 255 (25.5 kHz) is kept.
        let lp0 = synthetic_lame_frame(*b"Info", *b"LAME3.100", 1, 0, CrcMode::Valid);
        assert_eq!(parse_first_frame(&lp0).expect("lp0").lowpass_hz, None);
        let lp39 = synthetic_lame_frame(*b"Info", *b"LAME3.100", 1, 39, CrcMode::Valid);
        assert_eq!(parse_first_frame(&lp39).expect("lp39").lowpass_hz, None);
        let lp255 = synthetic_lame_frame(*b"Info", *b"LAME3.100", 1, 255, CrcMode::Valid);
        assert_eq!(
            parse_first_frame(&lp255).expect("lp255").lowpass_hz,
            Some(25_500)
        );
    }

    #[test]
    fn skips_stacked_id3v2_tags_and_false_syncword_in_leading_junk() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("stacked.mp3");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&id3v2_tag(64));
        bytes.extend_from_slice(&id3v2_tag(128));
        // Leading junk with a false MPEG-1 Layer III 32 kbps syncword (104 bytes)
        // followed by non-sync junk before the real Xing/LAME frame.
        bytes.extend_from_slice(&[0x00, 0x00, 0xFF, 0xFB, 0x10, 0x00]);
        bytes.extend_from_slice(&[0xAA; 120]);
        bytes.extend_from_slice(&synthetic_lame_frame(
            *b"Xing",
            *b"LAME4.1  ",
            4,
            221,
            CrcMode::Valid,
        ));
        std::fs::write(&path, &bytes).expect("write");

        let parsed = read(&path).expect("stacked id3 + false syncword");
        assert_eq!(parsed.encoder, "LAME4.1");
        assert_eq!(parsed.lowpass_hz, Some(22_100));
    }

    #[test]
    fn stops_at_confirmed_non_xing_audio_stream() {
        // Two valid consecutive MPEG-1 Layer III 128 kbps frames without Xing,
        // followed by a stray LAME frame later in the stream: must return None.
        let mut bytes = vec![0u8; 417 * 2];
        for start in [0, 417] {
            bytes[start..start + 4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
        }
        bytes.extend_from_slice(&synthetic_lame_frame(
            *b"Info",
            *b"LAME3.100",
            1,
            205,
            CrcMode::Valid,
        ));
        assert_eq!(parse_first_frame(&bytes), None);
    }

    #[test]
    fn skips_id3v2_and_reads_real_fixtures() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let low = read(&fixtures.join("noise-128k.mp3")).expect("128k fixture");
        assert!(low.encoder.starts_with("LAME"), "{low:?}");
        assert_eq!(low.lowpass_hz, Some(17_000));

        let high = read(&fixtures.join("noise-320k-from-128k.mp3")).expect("320k fixture");
        assert!(high.encoder.starts_with("LAME"), "{high:?}");
        assert_eq!(high.lowpass_hz, Some(20_500));
    }

    proptest! {
        #[test]
        fn parse_first_frame_never_panics_on_arbitrary_bytes(
            bytes in proptest::collection::vec(any::<u8>(), 0..2048)
        ) {
            if let Some(hdr) = parse_first_frame(&bytes) {
                prop_assert!(hdr.vbr_method < 16);
                if let Some(lp) = hdr.lowpass_hz {
                    prop_assert!((MIN_LOWPASS_HZ..=MAX_LOWPASS_HZ).contains(&lp));
                }
            }
        }

        #[test]
        fn read_never_panics_on_synthetic_id3_and_mpeg_streams(
            tag_sizes in proptest::collection::vec(0usize..128, 0..4),
            body in proptest::collection::vec(any::<u8>(), 0..1024),
        ) {
            let dir = tempfile::TempDir::new().expect("tempdir");
            let path = dir.path().join("fuzz.mp3");
            let mut bytes = Vec::new();
            for sz in tag_sizes {
                bytes.extend_from_slice(&id3v2_tag(sz));
            }
            bytes.extend_from_slice(&body);
            std::fs::write(&path, &bytes).expect("write");
            if let Some(hdr) = read(&path) {
                prop_assert!(hdr.vbr_method < 16);
                if let Some(lp) = hdr.lowpass_hz {
                    prop_assert!((MIN_LOWPASS_HZ..=MAX_LOWPASS_HZ).contains(&lp));
                }
            }
        }
    }
}
