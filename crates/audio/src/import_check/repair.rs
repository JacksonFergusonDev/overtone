//! Repaired copies for findings that are fixable without touching audio:
//! a wrong extension, an ID3v2 tag in front of a FLAC stream, junk
//! between an MP3's tags and its first frame, and an MP3's APE tag.
//!
//! A repair never changes the original. It writes a new file next to it,
//! made only of byte ranges copied from the original, and keeps it only if
//! its audio payload hashes the same as the original's and the check no
//! longer reports the fixed issues. Moving the library and the DJ apps to
//! the repaired file is relocation's job, as for FLAC conversions.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use overtone_fs::{FsError, ProtectedRoots};
use overtone_model::ImportIssue;

use super::{Content, check_file, check_file_as, sniff};
use crate::AudioError;
use crate::hash::hash_payload;
use crate::hash::source::{PayloadError, Source};
use crate::hash::tag_blocks::trailing_tags_start;

/// What a repair will write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairPlan {
    pub source: String,
    pub output: String,
    /// The extension the output gets, without the dot.
    pub extension: String,
    /// The findings the repaired copy no longer has.
    pub fixes: Vec<ImportIssue>,
    /// What the copy leaves out: ID3v2 frame IDs from a tag in front of a
    /// FLAC stream (FLAC keeps its own tags in the Vorbis comment), or
    /// "APE tag".
    pub dropped: Vec<String>,
    /// Byte ranges of the source, in the order they are written.
    pub keep: Vec<Range<u64>>,
}

/// Works out the repair for `path`, or `None` when nothing it found is
/// repairable. The output name is taken next to the original: the right
/// extension when that alone fixes it, otherwise `<name> (repaired).<ext>`.
pub fn plan_repair(path: &Path) -> Result<Option<RepairPlan>, AudioError> {
    let findings = check_file(path)?;
    let mut fixes: Vec<ImportIssue> = findings
        .iter()
        .filter(|f| f.repairable)
        .map(|f| f.issue)
        .collect();
    if fixes.is_empty() {
        return Ok(None);
    }
    let file = File::open(path).map_err(|e| AudioError::io(path, e))?;
    let mut src = Source::new(file).map_err(|e| AudioError::io(path, e))?;
    let content = sniff(&mut src).map_err(|e| payload_error(path, e))?;
    let len = src.len();
    let mut dropped = Vec::new();
    // Byte ranges left out of the copy.
    let mut remove: Vec<Range<u64>> = Vec::new();
    match content {
        Content::Flac { marker, .. } if fixes.contains(&ImportIssue::TagBeforeFlac) => {
            let tag = src
                .read_up_to(0, usize::try_from(marker).unwrap_or(0))
                .map_err(|e| payload_error(path, e))?;
            dropped = super::id3::frame_ids(&tag);
            remove.push(0..marker);
            fixes.retain(|f| matches!(f, ImportIssue::TagBeforeFlac | ImportIssue::WrongExtension));
        }
        Content::Mp3 {
            tags_end,
            first_frame,
            ..
        } => {
            if fixes.contains(&ImportIssue::JunkBeforeAudio) {
                remove.push(tags_end..first_frame);
            }
            if fixes.contains(&ImportIssue::ApeTag) || fixes.contains(&ImportIssue::LyricsTag) {
                let audio_end = trailing_tags_start(&mut src, first_frame, len)
                    .map_err(|e| payload_error(path, e))?;
                for range in super::mpeg::strippable_tail(&mut src, audio_end)
                    .map_err(|e| payload_error(path, e))?
                {
                    dropped.push(tail_name(&mut src, &range).map_err(|e| payload_error(path, e))?);
                    remove.push(range);
                }
            }
            fixes.retain(|f| {
                matches!(
                    f,
                    ImportIssue::JunkBeforeAudio
                        | ImportIssue::ApeTag
                        | ImportIssue::LyricsTag
                        | ImportIssue::WrongExtension
                )
            });
        }
        _ => fixes.retain(|f| *f == ImportIssue::WrongExtension),
    }
    remove.sort_by_key(|r| r.start);
    let mut keep = Vec::new();
    let mut at = 0;
    for range in remove {
        if range.start > at {
            keep.push(at..range.start);
        }
        at = at.max(range.end);
    }
    if at < len {
        keep.push(at..len);
    }
    if fixes.is_empty() {
        return Ok(None);
    }
    let current = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let extension = if fixes.contains(&ImportIssue::WrongExtension) {
        content.proper_extension().unwrap_or("bin").to_owned()
    } else {
        current.clone()
    };
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("track");
    let dir = path.parent().unwrap_or(Path::new("."));
    let plain = dir.join(format!("{stem}.{extension}"));
    let output = if extension != current && !plain.exists() {
        plain
    } else {
        dir.join(format!("{stem} (repaired).{extension}"))
    };
    Ok(Some(RepairPlan {
        source: path.to_string_lossy().into_owned(),
        output: output.to_string_lossy().into_owned(),
        extension,
        fixes,
        dropped,
        keep,
    }))
}

/// Writes and verifies the repaired copy. Nothing is left behind if the
/// copy fails verification, and an existing file is never replaced.
pub fn write_repair(roots: &ProtectedRoots, plan: &RepairPlan) -> Result<(), AudioError> {
    let source = PathBuf::from(&plan.source);
    let output = PathBuf::from(&plan.output);
    let original_hash = hash_payload(&source)?.hash;
    overtone_fs::create_new_via_temp(roots, &output, |temp| {
        copy_ranges(&source, &plan.keep, temp).map_err(|e| FsError::io(temp, e))?;
        let fail = |message: String| FsError::io(temp, io::Error::other(message));
        let repaired_hash = hash_payload(temp)
            .map_err(|e| fail(format!("the repaired copy doesn't hash: {e}")))?
            .hash;
        if repaired_hash != original_hash {
            return Err(fail(
                "the repaired copy's audio differs from the original".into(),
            ));
        }
        let left = check_file_as(temp, &plan.extension)
            .map_err(|e| fail(format!("the repaired copy can't be checked: {e}")))?;
        if let Some(still) = left.iter().find(|f| plan.fixes.contains(&f.issue)) {
            return Err(fail(format!(
                "the repaired copy still has: {}",
                still.detail
            )));
        }
        Ok(())
    })?;
    Ok(())
}

/// What the tag block at `range` is called, for the list of what a repair
/// leaves out.
fn tail_name(src: &mut Source<File>, range: &Range<u64>) -> Result<String, PayloadError> {
    let end = src.read_up_to(range.end - 9, 9)?;
    Ok(if end == b"LYRICS200" {
        "Lyrics3 tag"
    } else {
        "APE tag"
    }
    .to_owned())
}

fn copy_ranges(source: &Path, ranges: &[Range<u64>], target: &Path) -> io::Result<()> {
    let mut from = File::open(source)?;
    let mut to = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(target)?;
    for range in ranges {
        from.seek(SeekFrom::Start(range.start))?;
        let copied = io::copy(&mut (&mut from).take(range.end - range.start), &mut to)?;
        if copied != range.end - range.start {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the original got shorter while it was copied",
            ));
        }
    }
    to.flush()?;
    to.sync_all()
}

fn payload_error(path: &Path, err: PayloadError) -> AudioError {
    err.into_format_error(path).into()
}
