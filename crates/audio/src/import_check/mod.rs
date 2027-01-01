//! Structural checks for whether DJ apps are likely to import a file.
//!
//! Tolerant decoders (ffmpeg, Core Audio, most players) skip junk, resync
//! past damage, and ignore headers that contradict the stream, so a file can
//! play everywhere and still be refused by a DJ app's importer, which reads
//! headers strictly. The ffmpeg integrity check (`audit --integrity`) asks
//! "does it decode?". This module asks "is it built the way a strict reader
//! expects?": the format matches the extension, headers agree with the
//! audio that is actually there, and nothing sits where it shouldn't.
//!
//! Every check reads headers, tags, and frame headers only, never audio
//! samples, so it is cheap enough to run on every scanned file. Files are
//! opened read-only. Which findings actually stop Serato, Rekordbox, or
//! Traktor is not documented by any of them; see
//! `engineering/decisions/import-check.md` for the reasoning and the manual
//! checks that calibrate it.

mod flac;
mod id3;
mod iff;
mod mp4;
pub(crate) mod mpeg;
pub mod repair;
mod serato;
mod tail;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod third_party;

use std::fs::File;
use std::path::Path;

use overtone_model::{ImportFinding, ImportIssue};

use crate::AudioError;
use crate::hash::mpeg as mpeg_frames;
use crate::hash::source::{PayloadError, Source};
use crate::hash::tag_blocks::{id3v2_len, skip_id3v2_tags};

/// Bumped whenever a rule changes, so stored results for unchanged files
/// are recomputed.
pub const CHECKER_VERSION: u32 = 2;

/// One embedded picture larger than this is reported. Not a documented
/// limit of any app; large artwork is a commonly reported cause of slow or
/// failed imports.
pub const LARGE_ARTWORK_BYTES: usize = 4 * 1024 * 1024;

/// What a file actually contains, judged from its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Content {
    /// FLAC whose `fLaC` marker is at `marker`, after `tags` ID3v2 tags.
    Flac {
        marker: u64,
        tags: u32,
    },
    Wav,
    Aiff,
    Mp4,
    /// MPEG audio Layer III, after `tags` ID3v2 tags ending at `tags_end`.
    Mp3 {
        tags_end: u64,
        tags: u32,
        first_frame: u64,
    },
    /// MPEG audio Layer I or II.
    Mp2,
    /// Raw AAC in ADTS frames.
    Adts,
    Ogg,
    Wma,
    /// An HTML page or other text, usually a failed download.
    Text,
    /// Nothing but zero bytes at the start.
    Zeros,
    Unknown,
}

impl Content {
    fn name(self) -> &'static str {
        match self {
            Self::Flac { .. } => "FLAC",
            Self::Wav => "WAV",
            Self::Aiff => "AIFF",
            Self::Mp4 => "MP4 (AAC or ALAC)",
            Self::Mp3 { .. } => "MP3",
            Self::Mp2 => "MPEG Layer I or II (MP2)",
            Self::Adts => "raw AAC (ADTS)",
            Self::Ogg => "Ogg",
            Self::Wma => "WMA",
            Self::Text => "text",
            Self::Zeros => "empty",
            Self::Unknown => "unknown",
        }
    }

    /// The extension the contents should have, when every DJ app reads
    /// that format, so renaming is a safe repair.
    pub(crate) fn proper_extension(self) -> Option<&'static str> {
        match self {
            Self::Flac { .. } => Some("flac"),
            Self::Wav => Some("wav"),
            Self::Aiff => Some("aiff"),
            Self::Mp4 => Some("m4a"),
            Self::Mp3 { .. } => Some("mp3"),
            _ => None,
        }
    }

    /// Whether a file with `extension` (lowercase) is expected to hold this.
    fn matches_extension(self, extension: &str) -> bool {
        match self {
            Self::Flac { .. } => extension == "flac",
            Self::Wav => matches!(extension, "wav" | "wave"),
            Self::Aiff => matches!(extension, "aif" | "aiff" | "aifc"),
            Self::Mp4 => matches!(extension, "m4a" | "mp4" | "alac"),
            Self::Mp3 { .. } => extension == "mp3",
            Self::Adts => extension == "aac",
            Self::Ogg => matches!(extension, "ogg" | "oga" | "opus"),
            _ => false,
        }
    }
}

/// Collects findings for one file.
#[derive(Debug, Default)]
pub(crate) struct Findings(Vec<ImportFinding>);

impl Findings {
    pub(crate) fn add(&mut self, issue: ImportIssue, detail: impl Into<String>) {
        self.push(issue, detail, false);
    }

    pub(crate) fn add_repairable(&mut self, issue: ImportIssue, detail: impl Into<String>) {
        self.push(issue, detail, true);
    }

    fn push(&mut self, issue: ImportIssue, detail: impl Into<String>, repairable: bool) {
        // One finding per issue keeps lists readable; the first is the
        // most specific.
        if self.0.iter().any(|f| f.issue == issue) {
            return;
        }
        self.0.push(ImportFinding {
            issue,
            detail: detail.into(),
            repairable,
        });
    }

    pub(crate) fn has(&self, issue: ImportIssue) -> bool {
        self.0.iter().any(|f| f.issue == issue)
    }
}

/// Checks the file at `path` and returns what a strict importer may
/// object to, most serious first. An empty list means nothing was found.
/// Only I/O failures are errors; structural trouble is a finding.
pub fn check_file(path: &Path) -> Result<Vec<ImportFinding>, AudioError> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    check_file_as(path, &extension)
}

/// [`check_file`] for a file that will be named with `extension`, such as
/// a repaired copy still in its temporary file.
pub(crate) fn check_file_as(
    path: &Path,
    extension: &str,
) -> Result<Vec<ImportFinding>, AudioError> {
    let io = |source| AudioError::Io {
        path: path.to_path_buf(),
        source,
    };
    let file = File::open(path).map_err(io)?;
    let mut src = Source::new(file).map_err(io)?;
    let mut out = Findings::default();
    match inspect(&mut src, path, extension, &mut out) {
        Ok(()) => {}
        Err(PayloadError::Io(source)) => return Err(io(source)),
        Err(PayloadError::Malformed { container, reason }) => {
            out.add(ImportIssue::Unreadable, format!("{container}: {reason}"));
        }
        Err(PayloadError::Unrecognized) => {
            out.add(ImportIssue::Unreadable, "no audio structure found");
        }
    }
    let mut findings = out.0;
    findings.sort_by_key(|f| std::cmp::Reverse(f.issue.severity()));
    Ok(findings)
}

fn inspect(
    src: &mut Source<File>,
    path: &Path,
    extension: &str,
    out: &mut Findings,
) -> Result<(), PayloadError> {
    let content = sniff(src)?;
    if !content.matches_extension(extension) {
        let detail = format!(
            "the contents are {}, not what .{extension} promises",
            content.name()
        );
        match content.proper_extension() {
            Some(proper) => out.add_repairable(
                ImportIssue::WrongExtension,
                format!("{detail}; the file should end in .{proper}"),
            ),
            None if matches!(content, Content::Text | Content::Zeros | Content::Unknown) => {}
            None => out.add(ImportIssue::WrongExtension, detail),
        }
    }
    match content {
        Content::Flac { marker, tags } => flac::check(src, marker, tags, out),
        Content::Wav => iff::check_wav(src, out),
        Content::Aiff => iff::check_aiff(src, out),
        Content::Mp4 => mp4::check(src, path, out),
        Content::Mp3 {
            tags_end,
            tags,
            first_frame,
        } => mpeg::check(src, tags_end, tags, first_frame, out),
        Content::Adts => {
            out.add(
                ImportIssue::UnusualFormat,
                "raw AAC in ADTS frames, which most DJ apps don't read; they expect AAC in an .m4a file",
            );
            Ok(())
        }
        Content::Mp2 => {
            out.add(
                ImportIssue::UnusualFormat,
                "MPEG Layer I or II audio, which DJ apps don't read",
            );
            Ok(())
        }
        Content::Ogg | Content::Wma => Ok(()),
        Content::Text => {
            out.add(
                ImportIssue::Unreadable,
                "the file is text (often a web page saved by a failed download), not audio",
            );
            Ok(())
        }
        Content::Zeros => {
            out.add(
                ImportIssue::Unreadable,
                "the file starts with nothing but zero bytes, as an unfinished download does",
            );
            Ok(())
        }
        Content::Unknown => {
            out.add(
                ImportIssue::Unreadable,
                "no FLAC, MP3, AAC, MP4, WAV, or AIFF structure found",
            );
            Ok(())
        }
    }
}

/// Bytes of the head that must all be zero for [`Content::Zeros`].
const ZERO_HEAD: usize = 4096;

/// Works out what the file contains from its bytes alone.
pub(crate) fn sniff(src: &mut Source<File>) -> Result<Content, PayloadError> {
    let head = src.read_up_to(0, ZERO_HEAD)?;
    if head.starts_with(b"fLaC") {
        return Ok(Content::Flac { marker: 0, tags: 0 });
    }
    if head.len() >= 12
        && matches!(&head[..4], b"RIFF" | b"RF64" | b"BW64")
        && &head[8..12] == b"WAVE"
    {
        return Ok(Content::Wav);
    }
    if head.len() >= 12 && &head[..4] == b"FORM" && matches!(&head[8..12], b"AIFF" | b"AIFC") {
        return Ok(Content::Aiff);
    }
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        return Ok(Content::Mp4);
    }
    if head.starts_with(b"OggS") {
        return Ok(Content::Ogg);
    }
    // The ASF header object GUID.
    if head.starts_with(&[0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11]) {
        return Ok(Content::Wma);
    }
    let mut tags = 0;
    let mut tags_end = 0;
    if id3v2_len(&head).is_some() {
        let mut pos = 0;
        while let Some(len) = id3v2_len(&src.read_up_to(pos, 10)?) {
            tags += 1;
            pos = pos.saturating_add(len);
        }
        tags_end = skip_id3v2_tags(src, 0)?;
        if src.read_up_to(tags_end, 4)? == b"fLaC" {
            return Ok(Content::Flac {
                marker: tags_end,
                tags,
            });
        }
    }
    match mpeg_frames::first_frame(src, tags_end) {
        Ok((first_frame, Some(3))) => {
            return Ok(Content::Mp3 {
                tags_end,
                tags,
                first_frame,
            });
        }
        Ok((_, Some(_))) => return Ok(Content::Mp2),
        Ok((_, None)) => return Ok(Content::Adts),
        Err(PayloadError::Io(err)) => return Err(PayloadError::Io(err)),
        Err(_) => {}
    }
    if mpeg_frames::starts_with_adts(&head) {
        return Ok(Content::Adts);
    }
    if !head.is_empty() && head.iter().all(|b| *b == 0) {
        return Ok(Content::Zeros);
    }
    let text = head.trim_ascii_start();
    let lower: Vec<u8> = text.iter().take(64).map(u8::to_ascii_lowercase).collect();
    if lower.starts_with(b"<!doctype")
        || lower.starts_with(b"<html")
        || lower.starts_with(b"<?xml")
        || lower.starts_with(b"{")
    {
        return Ok(Content::Text);
    }
    Ok(Content::Unknown)
}

/// `samples` at `rate` as minutes and seconds, such as `4:07`.
pub(crate) fn clock(samples: u64, rate: u32) -> String {
    let secs = samples / u64::from(rate.max(1));
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Bytes as megabytes (1,000,000 bytes) with one decimal, as the app shows
/// sizes.
pub(crate) fn megabytes(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let mb = bytes as f64 / 1e6;
    format!("{mb:.1} MB")
}
