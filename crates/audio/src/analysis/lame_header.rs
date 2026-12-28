//! Reads the LAME extension tag from an MP3 file's first Xing/Info frame.
//!
//! LAME writes its own lowpass filter frequency (in 100 Hz steps, byte 10 of
//! the 36-byte LAME tag) alongside the encoder version, VBR method, and a
//! CRC-16/ARC checksum over the frame up to the tag CRC. When an MP3 carries
//! a verified LAME tag declaring a 19.5 to 22.1 kHz lowpass (such as LAME V0
//! or 320 kbps CBR), the verdict rules know the encoder's actual filter
//! ceiling rather than falling back to a conservative bitrate table.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Maximum bytes scanned after any ID3v2 tag to find the first MPEG frame.
const SCAN_BYTES: usize = 16_384;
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
    /// Declared lowpass filter frequency in Hz (`tag[10] * 100`), when non-zero
    /// and within plausible bounds.
    pub lowpass_hz: Option<u32>,
}

/// Reads the LAME tag from `path`, returning `None` for non-MP3 files, files
/// without a Xing/Info LAME extension, or tags whose CRC fails.
pub fn read(path: &Path) -> Option<LameHeader> {
    let mut file = File::open(path).ok()?;
    let mut head = [0u8; 10];
    file.read_exact(&mut head).ok()?;

    let start = if &head[..3] == b"ID3"
        && head[3] < 0xFF
        && head[4] < 0xFF
        && (head[6] | head[7] | head[8] | head[9]) & 0x80 == 0
    {
        let size = (u64::from(head[6]) << 21)
            | (u64::from(head[7]) << 14)
            | (u64::from(head[8]) << 7)
            | u64::from(head[9]);
        let footer = if head[5] & 0x10 != 0 { 10 } else { 0 };
        10 + size + footer
    } else {
        0
    };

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
    while i + 4 <= bytes.len() {
        if bytes[i] == 0xFF
            && bytes[i + 1] & 0xE0 == 0xE0
            && let Some(hdr) = parse_mpeg_header(&bytes[i..i + 4])
            && hdr.layer == 3
            && i + hdr.frame_len <= bytes.len()
        {
            return parse_lame_in_frame(&bytes[i..i + hdr.frame_len], hdr);
        }
        i += 1;
    }
    None
}

#[derive(Debug, Clone, Copy)]
struct MpegHeader {
    mpeg1: bool,
    layer: u8,
    crc_bytes: usize,
    side_info_len: usize,
    frame_len: usize,
}

fn parse_mpeg_header(b: &[u8]) -> Option<MpegHeader> {
    if b.len() < 4 || b[0] != 0xFF || b[1] & 0xE0 != 0xE0 {
        return None;
    }
    let version_bits = (b[1] >> 3) & 0x03;
    let layer_bits = (b[1] >> 1) & 0x03;
    let crc_bytes = if b[1] & 1 == 0 { 2 } else { 0 };
    let bitrate_idx = usize::from((b[2] >> 4) & 0x0F);
    let sr_idx = usize::from((b[2] >> 2) & 0x03);
    let padding = usize::from((b[2] >> 1) & 0x01);
    let mono = ((b[3] >> 6) & 0x03) == 3;

    if version_bits == 1 || layer_bits != 1 || bitrate_idx == 0 || bitrate_idx == 15 || sr_idx == 3
    {
        return None;
    }
    let mpeg1 = version_bits == 3;
    let bitrate_kbps: usize = if mpeg1 {
        const V1_L3: [usize; 16] = [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
        ];
        V1_L3[bitrate_idx]
    } else {
        const V2_L3: [usize; 16] = [
            0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
        ];
        V2_L3[bitrate_idx]
    };
    let sample_rate: usize = match version_bits {
        3 => [44_100, 48_000, 32_000][sr_idx],
        2 => [22_050, 24_000, 16_000][sr_idx],
        0 => [11_025, 12_000, 8_000][sr_idx],
        _ => return None,
    };
    let coeff = if mpeg1 { 144_000 } else { 72_000 };
    let frame_len = coeff * bitrate_kbps / sample_rate + padding;
    if frame_len < 48 {
        return None;
    }
    let side_info_len = match (mpeg1, mono) {
        (true, false) => 32,
        (false, true) => 9,
        (true, true) | (false, false) => 17,
    };
    Some(MpegHeader {
        mpeg1,
        layer: 3,
        crc_bytes,
        side_info_len,
        frame_len,
    })
}

fn parse_lame_in_frame(frame: &[u8], hdr: MpegHeader) -> Option<LameHeader> {
    let _ = hdr.mpeg1;
    let xing = 4 + hdr.crc_bytes + hdr.side_info_len;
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
    // Validate the LAME tag CRC-16/ARC when written (LAME always writes it;
    // Lavf/Lavc sometimes leaves it 0).
    let stored_crc = u16::from_be_bytes([tag[34], tag[35]]);
    if stored_crc != 0 {
        let computed = crate::import_check::mpeg::crc16(0, &frame[..at + 34]);
        if computed != stored_crc {
            return None;
        }
    }
    let encoder = String::from_utf8_lossy(&tag[..9])
        .trim_end_matches(['\0', ' '])
        .to_string();
    let vbr_method = tag[9] & 0x0F;
    let raw_lowpass = u32::from(tag[10]) * 100;
    let lowpass_hz = (MIN_LOWPASS_HZ..=MAX_LOWPASS_HZ)
        .contains(&raw_lowpass)
        .then_some(raw_lowpass);
    Some(LameHeader {
        encoder,
        vbr_method,
        lowpass_hz,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_lame_frame(
        xing_magic: [u8; 4],
        encoder: &[u8; 9],
        vbr_method: u8,
        lowpass_100hz: u8,
        corrupt_crc: bool,
    ) -> Vec<u8> {
        // MPEG-1 Layer III, 128 kbps, 44.1 kHz, joint stereo -> 417 bytes, side_info = 32.
        let mut frame = vec![0u8; 417];
        frame[0] = 0xFF;
        frame[1] = 0xFB;
        frame[2] = 0x90;
        frame[3] = 0x64;
        let xing = 4 + 32;
        frame[xing..xing + 4].copy_from_slice(&xing_magic);
        // flags = frames (1) | bytes (2)
        frame[xing + 4..xing + 8].copy_from_slice(&3u32.to_be_bytes());
        let lame = xing + 16;
        frame[lame..lame + 9].copy_from_slice(encoder);
        frame[lame + 9] = vbr_method;
        frame[lame + 10] = lowpass_100hz;
        let mut crc = crate::import_check::mpeg::crc16(0, &frame[..lame + 34]);
        if corrupt_crc {
            crc ^= 0x0001;
        }
        frame[lame + 34..lame + 36].copy_from_slice(&crc.to_be_bytes());
        frame
    }

    #[test]
    fn parses_valid_lame_cbr_and_vbr_headers() {
        let cbr = synthetic_lame_frame(*b"Info", b"LAME3.100", 1, 205, false);
        let parsed = parse_first_frame(&cbr).expect("cbr");
        assert_eq!(parsed.encoder, "LAME3.100");
        assert_eq!(parsed.vbr_method, 1);
        assert_eq!(parsed.lowpass_hz, Some(20_500));

        let vbr = synthetic_lame_frame(*b"Xing", b"LAME4.1  ", 4, 221, false);
        let parsed = parse_first_frame(&vbr).expect("vbr");
        assert_eq!(parsed.encoder, "LAME4.1");
        assert_eq!(parsed.vbr_method, 4);
        assert_eq!(parsed.lowpass_hz, Some(22_100));
    }

    #[test]
    fn rejects_corrupt_lame_crc() {
        let bad = synthetic_lame_frame(*b"Info", b"LAME3.100", 1, 205, true);
        assert_eq!(parse_first_frame(&bad), None);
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
}
