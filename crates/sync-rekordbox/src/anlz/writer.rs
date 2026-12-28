//! Binary encoders for Rekordbox `ANLZ0000.DAT` and `ANLZ0000.EXT`.
//!
//! All multi-byte integers in ANLZ files are big-endian.

use super::{AnlzError, AnlzFiles, AnlzTrackInput, BeatGridEntry, CueEntry, CueKind};

/// Fixed column count for monochrome preview waveform (`PWAV`).
pub const PWAV_COLUMNS: usize = 400;

/// Fixed column count for tiny preview waveform (`PWV2`).
pub const PWV2_COLUMNS: usize = 100;

/// Fixed column count for color preview waveform (`PWV4`).
pub const PWV4_COLUMNS: usize = 1200;

/// Detail waveform entry rate (150 columns per second, matching Pioneer CDJs).
pub const PWV3_ENTRIES_PER_SEC: usize = 150;

/// Cap detail waveforms at ~2 hours to avoid huge allocations on corrupt lengths.
const MAX_DETAIL_ENTRIES: usize = PWV3_ENTRIES_PER_SEC * 7200;

/// Standard Rekordbox hot cue RGB palette `(code, [r, g, b])` for `PCO2`.
const REKORDBOX_HOT_CUE_COLORS: &[(u8, [u8; 3])] = &[
    (0x01, [0x30, 0x5A, 0xFF]), // blue
    (0x05, [0x30, 0xD2, 0x6E]), // green
    (0x09, [0xE6, 0x28, 0x28]), // red
    (0x0D, [0xE6, 0x82, 0x1E]), // orange
    (0x12, [0xE6, 0xD2, 0x1E]), // yellow
    (0x16, [0x28, 0xE2, 0x14]), // lime
    (0x1E, [0x28, 0xC8, 0xE6]), // cyan
    (0x26, [0x64, 0x73, 0xFF]), // indigo
    (0x2D, [0xAA, 0x46, 0xFF]), // purple
    (0x31, [0xE6, 0x46, 0xC8]), // magenta
    (0x36, [0xFF, 0x3C, 0x78]), // pink
];

/// Standard Rekordbox memory cue color IDs (1..=8, matching `Colors` table).
const REKORDBOX_MEMORY_CUE_COLORS: &[(u8, [u8; 3])] = &[
    (1, [0xFF, 0x3C, 0x78]), // Pink
    (2, [0xE6, 0x28, 0x28]), // Red
    (3, [0xE6, 0x82, 0x1E]), // Orange
    (4, [0xE6, 0xD2, 0x1E]), // Yellow
    (5, [0x30, 0xD2, 0x6E]), // Green
    (6, [0x28, 0xC8, 0xE6]), // Aqua
    (7, [0x30, 0x5A, 0xFF]), // Blue
    (8, [0xAA, 0x46, 0xFF]), // Purple
];

/// Maximum characters preserved in a `PCP2` cue comment.
const MAX_CUE_COMMENT_CHARS: usize = 256;
/// Estimates the combined byte size of `ANLZ0000.DAT` and `ANLZ0000.EXT` for a
/// track during dry-run previews without decoding audio.
pub fn estimate_anlz_bytes(duration_ms: u64, path_len: usize) -> u64 {
    let detail = detail_entry_count(duration_ms) as u64;
    let ppth = 16 + (path_len as u64 + 1) * 2;
    let dat = 28 + ppth + 24 + (duration_ms / 400) * 8 + 420 + 120 + 48 + 16 * 56;
    let ext = 28 + ppth + 24 + detail + 48 + 40 + 16 * 128 + 24 + detail * 2 + 7224;
    dat + ext
}

fn detail_entry_count(duration_ms: u64) -> usize {
    let raw = (duration_ms.saturating_mul(PWV3_ENTRIES_PER_SEC as u64) + 500) / 1000;
    usize::try_from(raw)
        .unwrap_or(MAX_DETAIL_ENTRIES)
        .clamp(1, MAX_DETAIL_ENTRIES)
}

/// Encodes `ANLZ0000.DAT` and `ANLZ0000.EXT` for one track.
pub fn build_anlz(input: &AnlzTrackInput) -> Result<AnlzFiles, AnlzError> {
    if !input.file_path.starts_with('/') || input.file_path.contains('\\') {
        return Err(AnlzError::InvalidInput(format!(
            "ANLZ file_path must start with '/' and use forward slashes: {:?}",
            input.file_path
        )));
    }
    let mut hot_cues: Vec<&CueEntry> = input
        .cues
        .iter()
        .filter(|c| c.hot_cue_slot.is_some())
        .collect();
    hot_cues.sort_by_key(|c| (c.hot_cue_slot.unwrap_or(0), c.position_ms));

    let mut memory_cues: Vec<&CueEntry> = input
        .cues
        .iter()
        .filter(|c| c.hot_cue_slot.is_none())
        .collect();
    memory_cues.sort_by(|a, b| {
        let a_end = match a.kind {
            CueKind::Single => 0,
            CueKind::Loop { end_ms } => end_ms,
        };
        let b_end = match b.kind {
            CueKind::Single => 0,
            CueKind::Loop { end_ms } => end_ms,
        };
        a.position_ms
            .cmp(&b.position_ms)
            .then_with(|| a_end.cmp(&b_end))
            .then_with(|| a.comment.cmp(&b.comment))
    });

    let ppth = encode_ppth(&input.file_path);
    let pqtz = encode_pqtz(&input.beats);
    let pwav = encode_pwav(&input.waveform_buckets);
    let pwv2 = encode_pwv2(&input.waveform_buckets);
    let pcob_hot = encode_pcob(true, &hot_cues);
    let pcob_mem = encode_pcob(false, &memory_cues);

    let dat = wrap_pmai(&[&ppth, &pqtz, &pwav, &pwv2, &pcob_hot, &pcob_mem]);

    let detail_len = detail_entry_count(input.duration_ms);
    let pwv3 = encode_pwv3(&input.waveform_buckets, detail_len);
    let pco2_hot = encode_pco2(true, &hot_cues);
    let pco2_mem = encode_pco2(false, &memory_cues);
    let pwv5 = encode_pwv5(&input.waveform_buckets, detail_len);
    let pwv4 = encode_pwv4(&input.waveform_buckets);

    let ext = wrap_pmai(&[
        &ppth, &pwv3, &pcob_hot, &pcob_mem, &pco2_hot, &pco2_mem, &pwv5, &pwv4,
    ]);

    Ok(AnlzFiles { dat, ext })
}

fn wrap_pmai(tags: &[&[u8]]) -> Vec<u8> {
    const HEADER_LEN: u32 = 28;
    let body_len: usize = tags.iter().map(|t| t.len()).sum();
    let total_len = HEADER_LEN as usize + body_len;
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(b"PMAI");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(
        &u32::try_from(total_len)
            .expect("ANLZ file size fits in u32")
            .to_be_bytes(),
    );
    // Standard Pioneer PMAI header constants (observed across Rekordbox 5/6/7).
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    for tag in tags {
        out.extend_from_slice(tag);
    }
    out
}

fn encode_utf16be_nul(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((text.len() + 1) * 2);
    let mut buf = [0u16; 2];
    for ch in text.chars().filter(|&c| c != '\0') {
        for unit in ch.encode_utf16(&mut buf) {
            out.extend_from_slice(&unit.to_be_bytes());
        }
    }
    out.extend_from_slice(&[0x00, 0x00]);
    out
}

fn sanitize_cue_comment(comment: &str) -> String {
    comment
        .chars()
        .filter(|&c| c != '\0' && !c.is_control())
        .take(MAX_CUE_COMMENT_CHARS)
        .collect()
}

fn encode_ppth(file_path: &str) -> Vec<u8> {
    const HEADER_LEN: u32 = 16;
    let encoded = encode_utf16be_nul(file_path);
    let len_path = u32::try_from(encoded.len()).expect("path length fits in u32");
    let len_tag = HEADER_LEN + len_path;
    let mut out = Vec::with_capacity(len_tag as usize);
    out.extend_from_slice(b"PPTH");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(&len_tag.to_be_bytes());
    out.extend_from_slice(&len_path.to_be_bytes());
    out.extend_from_slice(&encoded);
    out
}

fn encode_pqtz(beats: &[BeatGridEntry]) -> Vec<u8> {
    const HEADER_LEN: u32 = 24;
    let count = u32::try_from(beats.len()).expect("beat count fits in u32");
    let len_tag = HEADER_LEN + count * 8;
    let mut out = Vec::with_capacity(len_tag as usize);
    out.extend_from_slice(b"PQTZ");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(&len_tag.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0x0008_0000u32.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for beat in beats {
        out.extend_from_slice(&beat.beat_number.clamp(1, 4).to_be_bytes());
        out.extend_from_slice(&beat.tempo_hundredths.to_be_bytes());
        out.extend_from_slice(&beat.time_ms.to_be_bytes());
    }
    out
}

/// Resamples Overtone's `[min, max]` amplitude buckets (`-1.0..=1.0`) into
/// `count` normalized peak levels in `0.0..=1.0`.
fn sample_amplitudes(buckets: &[[f32; 2]], count: usize) -> Vec<f32> {
    if count == 0 {
        return Vec::new();
    }
    if buckets.is_empty() {
        return vec![0.0; count];
    }
    let src_len = buckets.len();
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let lo = i * src_len / count;
        let hi = (((i + 1) * src_len) / count).max(lo + 1).min(src_len);
        let mut peak = 0.0f32;
        for &[min, max] in &buckets[lo..hi] {
            let amp = min.abs().max(max.abs());
            if amp.is_finite() {
                peak = peak.max(amp);
            }
        }
        out.push(peak.clamp(0.0, 1.0));
    }
    out
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn encode_mono_byte(amp: f32) -> u8 {
    let height = (amp * 31.0).round().clamp(0.0, 31.0) as u8;
    // Higher peaks get brighter whiteness (bits 5..7) for visual contrast on CDJs.
    let whiteness = ((amp * 5.0).round().clamp(1.0, 5.0) as u8) & 0x07;
    (whiteness << 5) | (height & 0x1F)
}

fn encode_pwav(buckets: &[[f32; 2]]) -> Vec<u8> {
    const HEADER_LEN: u32 = 20;
    let len_preview = u32::try_from(PWAV_COLUMNS).expect("400 fits in u32");
    let len_tag = HEADER_LEN + len_preview;
    let mut out = Vec::with_capacity(len_tag as usize);
    out.extend_from_slice(b"PWAV");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(&len_tag.to_be_bytes());
    out.extend_from_slice(&len_preview.to_be_bytes());
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    for amp in sample_amplitudes(buckets, PWAV_COLUMNS) {
        out.push(encode_mono_byte(amp));
    }
    out
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn encode_pwv2(buckets: &[[f32; 2]]) -> Vec<u8> {
    const HEADER_LEN: u32 = 20;
    let len_preview = u32::try_from(PWV2_COLUMNS).expect("100 fits in u32");
    let len_tag = HEADER_LEN + len_preview;
    let mut out = Vec::with_capacity(len_tag as usize);
    out.extend_from_slice(b"PWV2");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(&len_tag.to_be_bytes());
    out.extend_from_slice(&len_preview.to_be_bytes());
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    for amp in sample_amplitudes(buckets, PWV2_COLUMNS) {
        let height = (amp * 15.0).round().clamp(0.0, 15.0) as u8;
        out.push(height & 0x0F);
    }
    out
}

fn encode_pwv3(buckets: &[[f32; 2]], detail_len: usize) -> Vec<u8> {
    const HEADER_LEN: u32 = 24;
    let len_entries = u32::try_from(detail_len).expect("detail_len fits in u32");
    let len_tag = HEADER_LEN + len_entries;
    let mut out = Vec::with_capacity(len_tag as usize);
    out.extend_from_slice(b"PWV3");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(&len_tag.to_be_bytes());
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&len_entries.to_be_bytes());
    out.extend_from_slice(&0x0096_0000u32.to_be_bytes());
    for amp in sample_amplitudes(buckets, detail_len) {
        out.push(encode_mono_byte(amp));
    }
    out
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn encode_pwv4(buckets: &[[f32; 2]]) -> Vec<u8> {
    const HEADER_LEN: u32 = 24;
    let len_entries = u32::try_from(PWV4_COLUMNS).expect("1200 fits in u32");
    let len_tag = HEADER_LEN + len_entries * 6;
    let mut out = Vec::with_capacity(len_tag as usize);
    out.extend_from_slice(b"PWV4");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(&len_tag.to_be_bytes());
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&len_entries.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    for amp in sample_amplitudes(buckets, PWV4_COLUMNS) {
        let level = (amp * 127.0).round().clamp(0.0, 127.0) as u8;
        let d0 = level / 2;
        let d1 = 127u8; // neutral luminance multiplier
        let d2 = level; // blue-wave intensity
        // Map peak level across Pioneer RGB channels (warm blue/cyan/amber gradient).
        let d3 = ((amp * 96.0).round().clamp(0.0, 127.0) as u8) & 0x7F; // red
        let d4 = ((amp * 112.0).round().clamp(0.0, 127.0) as u8) & 0x7F; // green
        let d5 = level & 0x7F; // blue + front height
        out.extend_from_slice(&[d0, d1, d2, d3, d4, d5]);
    }
    out
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn encode_pwv5(buckets: &[[f32; 2]], detail_len: usize) -> Vec<u8> {
    const HEADER_LEN: u32 = 24;
    let len_entries = u32::try_from(detail_len).expect("detail_len fits in u32");
    let len_tag = HEADER_LEN + len_entries * 2;
    let mut out = Vec::with_capacity(len_tag as usize);
    out.extend_from_slice(b"PWV5");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(&len_tag.to_be_bytes());
    out.extend_from_slice(&2u32.to_be_bytes());
    out.extend_from_slice(&len_entries.to_be_bytes());
    out.extend_from_slice(&0x0096_0305u32.to_be_bytes());
    for amp in sample_amplitudes(buckets, detail_len) {
        let height = u16::from((amp * 31.0).round().clamp(0.0, 31.0) as u8);
        // 3-bit RGB channels: deep blue for quiet, cyan/amber for loud transients.
        let red = u16::from((amp * 6.0).round().clamp(1.0, 7.0) as u8);
        let green = u16::from((amp * 7.0).round().clamp(2.0, 7.0) as u8);
        let blue = u16::from((7.0 - amp * 2.0).round().clamp(3.0, 7.0) as u8);
        let packed = (red << 13) | (green << 10) | (blue << 7) | (height << 2);
        out.extend_from_slice(&packed.to_be_bytes());
    }
    out
}

fn encode_pcob(is_hot_cue: bool, cues: &[&CueEntry]) -> Vec<u8> {
    const HEADER_LEN: u32 = 24;
    const ENTRY_LEN: u32 = 56;
    const ENTRY_HEADER_LEN: u32 = 28;

    let count = u16::try_from(cues.len().min(usize::from(u16::MAX))).expect("clamped");
    let len_tag = HEADER_LEN + u32::from(count) * ENTRY_LEN;
    let mut out = Vec::with_capacity(len_tag as usize);
    out.extend_from_slice(b"PCOB");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(&len_tag.to_be_bytes());
    out.extend_from_slice(&u32::from(is_hot_cue).to_be_bytes()); // 1 = hotcue, 0 = memory
    out.extend_from_slice(&0u16.to_be_bytes()); // unk
    out.extend_from_slice(&count.to_be_bytes());
    let memory_count: i32 = if is_hot_cue || count == 0 {
        -1
    } else {
        i32::from(count)
    };
    out.extend_from_slice(&memory_count.to_be_bytes());

    for (idx, cue) in cues.iter().take(usize::from(count)).enumerate() {
        let hot_cue_num = u32::from(cue.hot_cue_slot.unwrap_or(0));
        let (order_first, order_last) = if is_hot_cue {
            (0xFFFFu16, 0xFFFFu16)
        } else {
            let first = if idx == 0 {
                0xFFFF
            } else {
                u16::try_from(idx - 1).unwrap_or(0xFFFF)
            };
            let last = if idx + 1 == usize::from(count) {
                0xFFFF
            } else {
                u16::try_from(idx + 1).unwrap_or(0xFFFF)
            };
            (first, last)
        };
        let (cue_type, loop_time) = match cue.kind {
            CueKind::Single => (1u8, u32::MAX),
            CueKind::Loop { end_ms } => (2u8, end_ms),
        };

        out.extend_from_slice(b"PCPT");
        out.extend_from_slice(&ENTRY_HEADER_LEN.to_be_bytes());
        out.extend_from_slice(&ENTRY_LEN.to_be_bytes());
        out.extend_from_slice(&hot_cue_num.to_be_bytes());
        out.extend_from_slice(&4u32.to_be_bytes()); // status = enabled
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // u1
        out.extend_from_slice(&order_first.to_be_bytes());
        out.extend_from_slice(&order_last.to_be_bytes());
        out.push(cue_type);
        out.push(0x00);
        out.extend_from_slice(&1000u16.to_be_bytes()); // u2
        out.extend_from_slice(&cue.position_ms.to_be_bytes());
        out.extend_from_slice(&loop_time.to_be_bytes());
        out.extend_from_slice(&[0u8; 16]);
    }
    out
}

fn nearest_palette_code(palette: &[(u8, [u8; 3])], rgb: [u8; 3]) -> u8 {
    palette
        .iter()
        .min_by_key(|(_, color)| {
            let dr = i32::from(rgb[0]) - i32::from(color[0]);
            let dg = i32::from(rgb[1]) - i32::from(color[1]);
            let db = i32::from(rgb[2]) - i32::from(color[2]);
            dr * dr + dg * dg + db * db
        })
        .map_or(0, |(code, _)| *code)
}

fn nearest_hot_cue_color_code(rgb: [u8; 3]) -> u8 {
    nearest_palette_code(REKORDBOX_HOT_CUE_COLORS, rgb)
}

fn nearest_memory_cue_color_id(rgb: [u8; 3]) -> u8 {
    nearest_palette_code(REKORDBOX_MEMORY_CUE_COLORS, rgb)
}

fn encode_pco2(is_hot_cue: bool, cues: &[&CueEntry]) -> Vec<u8> {
    const HEADER_LEN: u32 = 20;
    const ENTRY_HEADER_LEN: u32 = 16;

    let count = u16::try_from(cues.len().min(usize::from(u16::MAX))).expect("clamped");
    let mut entries_buf = Vec::new();
    for cue in cues.iter().take(usize::from(count)) {
        let hot_cue_num = u32::from(cue.hot_cue_slot.unwrap_or(0));
        let (cue_type, loop_time) = match cue.kind {
            CueKind::Single => (1u8, u32::MAX),
            CueKind::Loop { end_ms } => (2u8, end_ms),
        };
        let clean_comment = sanitize_cue_comment(&cue.comment);
        let comment_bytes = if clean_comment.is_empty() {
            Vec::new()
        } else {
            encode_utf16be_nul(&clean_comment)
        };
        let len_comment = u32::try_from(comment_bytes.len()).expect("comment length fits in u32");
        let len_entry = 48u32 + len_comment;

        let (color_code, [r, g, b]) = match cue.color_rgb {
            Some(rgb) => (nearest_hot_cue_color_code(rgb), rgb),
            None => (0u8, [0, 0, 0]),
        };
        let memory_color_id = if is_hot_cue {
            0x00
        } else {
            cue.color_rgb.map_or(0x00, nearest_memory_cue_color_id)
        };

        entries_buf.extend_from_slice(b"PCP2");
        entries_buf.extend_from_slice(&ENTRY_HEADER_LEN.to_be_bytes());
        entries_buf.extend_from_slice(&len_entry.to_be_bytes());
        entries_buf.extend_from_slice(&hot_cue_num.to_be_bytes());
        entries_buf.push(cue_type);
        entries_buf.extend_from_slice(&[0x00, 0x03, 0xE8]);
        entries_buf.extend_from_slice(&cue.position_ms.to_be_bytes());
        entries_buf.extend_from_slice(&loop_time.to_be_bytes());
        entries_buf.push(memory_color_id); // color_id (memory cue color 1..=8)
        entries_buf.extend_from_slice(&[0u8; 7]);
        entries_buf.extend_from_slice(&0u16.to_be_bytes()); // loop_enumerator
        entries_buf.extend_from_slice(&0u16.to_be_bytes()); // loop_denominator
        entries_buf.extend_from_slice(&len_comment.to_be_bytes());
        entries_buf.extend_from_slice(&comment_bytes);
        entries_buf.push(color_code);
        entries_buf.push(r);
        entries_buf.push(g);
        entries_buf.push(b);
    }

    let len_tag = HEADER_LEN + u32::try_from(entries_buf.len()).expect("PCO2 size fits in u32");
    let mut out = Vec::with_capacity(len_tag as usize);
    out.extend_from_slice(b"PCO2");
    out.extend_from_slice(&HEADER_LEN.to_be_bytes());
    out.extend_from_slice(&len_tag.to_be_bytes());
    out.extend_from_slice(&u32::from(is_hot_cue).to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // unknown
    out.extend_from_slice(&entries_buf);
    out
}
