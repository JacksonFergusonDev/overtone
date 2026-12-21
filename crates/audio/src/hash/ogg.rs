//! Ogg (Opus and Vorbis): the payload is every audio packet's bytes,
//! excluding Ogg page headers and header/comment packets.
//!
//! Editing Vorbis comments or cover art in an Ogg stream rewrites the comment
//! packet (`OpusTags` or `\x03vorbis`), which can change its page count and
//! therefore changes the page sequence numbers and CRCs of every following
//! page. Returning only the audio segment byte ranges keeps the hash invariant
//! across tag and artwork edits while still hashing every encoded audio byte.

use std::io::{Read, Seek};
use std::ops::Range;

use overtone_model::AudioFormat;

use super::PayloadLayout;
use super::source::{PayloadError, Source};

const CONTAINER: &str = "Ogg";
const OGG_HEADER_LEN: u64 = 27;
const FLAG_BOS: u8 = 0x02;

pub(super) fn is_ogg(head: &[u8]) -> bool {
    head.len() >= 5 && &head[..4] == b"OggS" && head[4] == 0
}

/// Walks every Ogg page and collects the byte ranges of audio packets
/// (packet 2+ for Opus, packet 3+ for Vorbis).
pub(super) fn layout<R: Read + Seek>(src: &mut Source<R>) -> Result<PayloadLayout, PayloadError> {
    let mut pos: u64 = 0;
    let file_len = src.len();
    let mut format: Option<AudioFormat> = None;
    let mut audio_serial: Option<u32> = None;
    let mut audio_start_packet: u64 = 0;
    let mut packet_index: u64 = 0;
    let mut ranges: Vec<Range<u64>> = Vec::new();

    while pos < file_len {
        let header: [u8; 27] = src.array_at(CONTAINER, pos)?;
        if &header[..4] != b"OggS" {
            return Err(PayloadError::malformed(
                CONTAINER,
                format!("expected OggS page capture at byte {pos}"),
            ));
        }
        if header[4] != 0 {
            return Err(PayloadError::malformed(
                CONTAINER,
                format!("unsupported Ogg version {} at byte {pos}", header[4]),
            ));
        }
        let header_type = header[5];
        let serial = u32::from_le_bytes([header[14], header[15], header[16], header[17]]);
        let num_segments = usize::from(header[26]);
        let seg_table_pos = pos + OGG_HEADER_LEN;
        let payload_pos = seg_table_pos + num_segments as u64;
        if payload_pos > file_len {
            return Err(PayloadError::malformed(
                CONTAINER,
                format!("page segment table at byte {pos} runs past end of file"),
            ));
        }

        let mut seg_buf = [0_u8; 255];
        let seg_table = &mut seg_buf[..num_segments];
        src.read_exact_at(CONTAINER, seg_table_pos, seg_table)?;
        let payload_len: u64 = seg_table.iter().map(|&b| u64::from(b)).sum();
        let next_pos = payload_pos + payload_len;
        if next_pos > file_len {
            return Err(PayloadError::malformed(
                CONTAINER,
                format!("page payload at byte {pos} runs past end of file"),
            ));
        }

        let is_bos = header_type & FLAG_BOS != 0;
        if is_bos && (audio_serial.is_none() || audio_serial != Some(serial)) {
            // Identify the codec from the BOS page's first packet.
            let id_len = usize::try_from(payload_len.min(8)).unwrap_or(8);
            let mut id_buf = [0_u8; 8];
            let id = &mut id_buf[..id_len];
            src.read_exact_at(CONTAINER, payload_pos, id)?;
            if id.starts_with(b"OpusHead") {
                if format.is_none() {
                    format = Some(AudioFormat::Opus);
                }
                audio_serial = Some(serial);
                audio_start_packet = 2; // OpusHead (0), OpusTags (1), audio (2+)
                packet_index = 0;
            } else if id.starts_with(b"\x01vorbis") {
                if format.is_none() {
                    format = Some(AudioFormat::Vorbis);
                }
                audio_serial = Some(serial);
                audio_start_packet = 3; // ident (0), comment (1), setup (2), audio (3+)
                packet_index = 0;
            } else if audio_serial.is_none() {
                return Err(PayloadError::Unrecognized);
            } else {
                // Secondary logical stream (e.g. skeleton/text) in a multiplexed Ogg.
                pos = next_pos;
                continue;
            }
        }

        if audio_serial != Some(serial) {
            pos = next_pos;
            continue;
        }

        let mut seg_pos = payload_pos;
        for &lacing in seg_table.iter() {
            let seg_len = u64::from(lacing);
            let seg_end = seg_pos + seg_len;
            if packet_index >= audio_start_packet && seg_len > 0 {
                if let Some(last) = ranges.last_mut()
                    && last.end == seg_pos
                {
                    last.end = seg_end;
                } else {
                    ranges.push(seg_pos..seg_end);
                }
            }
            seg_pos = seg_end;
            if lacing < 255 {
                packet_index += 1;
            }
        }

        pos = next_pos;
    }

    let Some(format) = format else {
        return Err(PayloadError::Unrecognized);
    };
    if ranges.is_empty() {
        return Err(PayloadError::malformed(CONTAINER, "no audio packets"));
    }

    Ok(PayloadLayout {
        format: Some(format),
        ranges,
    })
}
