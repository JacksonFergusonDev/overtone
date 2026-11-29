//! Serato's own data in a file: GEOB frames in ID3v2 tags and `SERATO_*`
//! Vorbis fields in FLAC. Layouts follow Holzhaus/serato-tags
//! (`docs/fileformats.md`). Only structure is checked, so any value Serato
//! writes passes; a field that doesn't parse is what Serato has been seen
//! to fail on.

use overtone_model::ImportIssue;

use super::Findings;
use crate::convert::decode_base64_lenient;

/// The decoded prefix of every `SERATO_*` Vorbis field.
const FLAC_PREFIX: &[u8] = b"application/octet-stream\0\0";

// Only these hold GEOB frames; others (SERATO_ANALYSIS_FLAGS) are
// FLAC-only values with their own encoding.
const GEOB_KEYS: &[&str] = &[
    "SERATO_ANALYSIS",
    "SERATO_AUTOGAIN",
    "SERATO_BEATGRID",
    "SERATO_MARKERS_V2",
    "SERATO_OVERVIEW",
    "SERATO_TEMPO_MAP",
    "SERATO_RELVOL",
    "SERATO_VIDEO_ASSOC",
];

/// Checks one GEOB payload by its description. Unknown descriptions and
/// non-Serato frames pass.
pub(super) fn check_field(description: &str, payload: &[u8], out: &mut Findings) {
    let problem = match description {
        "Serato Markers2" => markers2(payload),
        "Serato BeatGrid" => beatgrid(payload),
        "Serato Overview" => overview(payload),
        "Serato Autotags" => autotags(payload),
        "Serato Markers_" => markers_v1(payload),
        "Serato Analysis" => (payload.len() < 2).then_some("is empty"),
        _ => None,
    };
    if let Some(problem) = problem {
        out.add(
            ImportIssue::DamagedSeratoData,
            format!("{description} {problem}; Serato rewrites it when it analyses the file again"),
        );
    }
}

/// Checks the `SERATO_*` entries of a FLAC Vorbis comment.
pub(super) fn check_vorbis(entries: &[Vec<u8>], out: &mut Findings) {
    for entry in entries {
        let Some(eq) = entry.iter().position(|b| *b == b'=') else {
            continue;
        };
        let key = &entry[..eq];
        if key.len() < 7 || !key[..7].eq_ignore_ascii_case(b"SERATO_") {
            continue;
        }
        let key = String::from_utf8_lossy(key).to_ascii_uppercase();
        if !GEOB_KEYS.contains(&key.as_str()) {
            continue;
        }
        let Some(decoded) = decode_base64_lenient(&entry[eq + 1..]) else {
            out.add(
                ImportIssue::DamagedSeratoData,
                format!("{key} isn't valid base64"),
            );
            continue;
        };
        let Some(rest) = decoded.strip_prefix(FLAC_PREFIX) else {
            out.add(
                ImportIssue::DamagedSeratoData,
                format!("{key} has the wrong header"),
            );
            continue;
        };
        let Some(nul) = rest.iter().position(|b| *b == 0) else {
            out.add(
                ImportIssue::DamagedSeratoData,
                format!("{key} has no field name"),
            );
            continue;
        };
        let description = String::from_utf8_lossy(&rest[..nul]);
        check_field(&description, &rest[nul + 1..], out);
    }
}

/// Checks the value of an M4A's `----:com.serato.dj:markers` tag: base64
/// of the same wrapper FLAC fields use, around a `Markers_` block that holds
/// 14 entries of 19 bytes (22 in ID3 tags).
pub(super) fn check_mp4_markers(value: &[u8], out: &mut Findings) {
    let problem = decode_base64_lenient(value)
        .and_then(|decoded| {
            let rest = decoded.strip_prefix(FLAC_PREFIX)?;
            let nul = rest.iter().position(|b| *b == 0)?;
            Some(mp4_markers(&rest[nul + 1..]))
        })
        .unwrap_or(Some("has the wrong header"));
    if let Some(problem) = problem {
        out.add(
            ImportIssue::DamagedSeratoData,
            format!(
                "Serato Markers_ (in the M4A's tags) {problem}; Serato rewrites it when it analyses the file again"
            ),
        );
    }
}

fn mp4_markers(payload: &[u8]) -> Option<&'static str> {
    if !payload.starts_with(&[0x02, 0x05]) {
        return Some("has an unknown version");
    }
    let Some(count) = payload.get(2..6) else {
        return Some("is cut off");
    };
    let count = u32::from_be_bytes([count[0], count[1], count[2], count[3]]) as usize;
    // A stray byte from Serato's base64 may follow.
    let expected = count.checked_mul(19).and_then(|n| n.checked_add(10));
    (!matches!(expected, Some(n) if payload.len() == n || payload.len() == n + 1))
        .then_some("doesn't match its own marker count")
}

fn markers2(payload: &[u8]) -> Option<&'static str> {
    let Some(text) = payload.strip_prefix(&[0x01, 0x01]) else {
        return Some("has an unknown version");
    };
    let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
    let text = &text[..end];
    if text.is_empty() {
        // Serato writes an empty field for tracks without markers.
        return None;
    }
    let Some(decoded) = decode_base64_lenient(text) else {
        return Some("isn't valid base64");
    };
    let Some(mut rest) = decoded.strip_prefix(&[0x01, 0x01]) else {
        return Some("has an unknown inner version");
    };
    while let Some(&first) = rest.first() {
        if first == 0 {
            return None;
        }
        let Some(nul) = rest.iter().position(|b| *b == 0) else {
            return Some("has an entry without a name");
        };
        let name = &rest[..nul];
        if name.is_empty() || !name.iter().all(u8::is_ascii_uppercase) {
            // Serato stops at the first entry it doesn't recognize, which
            // is how it reads fields other tools appended to.
            return None;
        }
        let Some(len_bytes) = rest.get(nul + 1..nul + 5) else {
            return Some("ends inside an entry");
        };
        let len =
            u32::from_be_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]]) as usize;
        let body_start = nul + 5;
        let Some(body) = rest.get(body_start..body_start + len) else {
            return Some("has an entry longer than the field");
        };
        let fits = match name {
            b"COLOR" => body.len() == 4,
            b"CUE" => body.len() >= 13,
            b"LOOP" => body.len() >= 21,
            b"BPMLOCK" => body.len() == 1,
            _ => true,
        };
        if !fits {
            return Some("has a cue, loop, or color entry of the wrong size");
        }
        rest = &rest[body_start + len..];
    }
    None
}

fn beatgrid(payload: &[u8]) -> Option<&'static str> {
    if !payload.starts_with(&[0x01, 0x00]) {
        return Some("has an unknown version");
    }
    let Some(count) = payload.get(2..6) else {
        return Some("is cut off");
    };
    let count = u32::from_be_bytes([count[0], count[1], count[2], count[3]]) as usize;
    let expected = count.checked_mul(8).and_then(|n| n.checked_add(7));
    (expected != Some(payload.len())).then_some("doesn't match its own marker count")
}

fn overview(payload: &[u8]) -> Option<&'static str> {
    if !payload.starts_with(&[0x01, 0x05]) {
        return Some("has an unknown version");
    }
    // FLAC fields decode with one stray byte from Serato's base64.
    ((payload.len() - 2) % 16 > 1).then_some("is not a whole number of blocks")
}

fn autotags(payload: &[u8]) -> Option<&'static str> {
    let Some(rest) = payload.strip_prefix(&[0x01, 0x01]) else {
        return Some("has an unknown version");
    };
    let values: Vec<&[u8]> = rest.split(|b| *b == 0).filter(|v| !v.is_empty()).collect();
    let numeric = |v: &&[u8]| std::str::from_utf8(v).is_ok_and(|s| s.trim().parse::<f64>().is_ok());
    (values.len() < 3 || !values.iter().take(3).all(numeric))
        .then_some("doesn't hold BPM and gain values")
}

fn markers_v1(payload: &[u8]) -> Option<&'static str> {
    if !payload.starts_with(&[0x02, 0x05]) {
        // MP4 and older variants use other encodings; leave them alone.
        return None;
    }
    let Some(count) = payload.get(2..6) else {
        return Some("is cut off");
    };
    let count = u32::from_be_bytes([count[0], count[1], count[2], count[3]]) as usize;
    let expected = count.checked_mul(22).and_then(|n| n.checked_add(10));
    (expected != Some(payload.len())).then_some("doesn't match its own marker count")
}
