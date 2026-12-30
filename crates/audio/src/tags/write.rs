//! Safe Comment writes: the byte-level splicer ([`super::splice`]) writes
//! a copy with only the Comment changed, independent walkers verify it,
//! and only then does the copy atomically replace the original.

use std::path::Path;

use lofty::file::FileType;
use overtone_fs::{FileStamp, FsError, ProtectedRoots};
use overtone_model::TrackTags;

use super::raw::{self, Container, Id3v2Layout, Layout};
use super::read::{detect, read_as, read_tolerant, read_with, scan_options};
use super::splice::{self, Editor};
use super::verify::{Verifier, VerifyTarget};
use super::{WriteOutcome, WriteReport, meta};
use crate::AudioError;

fn refused(path: &Path, reason: impl Into<String>) -> AudioError {
    AudioError::WriteRefused {
        path: path.to_path_buf(),
        reason: reason.into(),
    }
}

fn failed(path: &Path, check: &'static str, detail: impl Into<String>) -> AudioError {
    AudioError::VerificationFailed {
        path: path.to_path_buf(),
        check,
        detail: detail.into(),
    }
}

/// The container Overtone can write for this file, or why it can't.
pub(crate) fn writable_container(path: &Path) -> Result<Container, AudioError> {
    match detect(path)? {
        FileType::Mpeg => Ok(Container::Mp3),
        FileType::Flac => Ok(Container::Flac),
        FileType::Wav => Ok(Container::Wav),
        FileType::Aiff => Ok(Container::Aiff),
        FileType::Mp4 => Ok(Container::Mp4),
        other => Err(AudioError::UnsupportedFormat(format!(
            "writing tags to {other:?} files is not supported"
        ))),
    }
}

/// Inspects the original and refuses structures the writer can't preserve.
pub(crate) fn preflight(path: &Path, container: Container) -> Result<Layout, AudioError> {
    let layout = raw::inspect(path, container).map_err(|err| refused(path, err.0))?;
    for tag in [&layout.id3v2, &layout.second_id3v2].into_iter().flatten() {
        if let Some((_, key, _)) = tag.target_comment() {
            let same = tag
                .frames
                .iter()
                .filter(|f| f.comment().is_some_and(|(k, _)| k == key))
                .count();
            if same > 1 {
                return Err(refused(
                    path,
                    "it has several Comment frames with the same language and description",
                ));
            }
        }
    }
    if let Some(flac) = &layout.flac {
        if flac.id3_prefix.is_some() {
            return Err(refused(
                path,
                "it has an ID3v2 tag in front of the FLAC stream",
            ));
        }
        flac.vorbis_comment().map_err(|err| refused(path, err.0))?;
    }
    if let Some(atoms) = &layout.mp4 {
        super::mp4::check_targets(&atoms.items, &[super::mp4::comment_op(None)])
            .map_err(|reason| refused(path, reason))?;
    }
    Ok(layout)
}

/// The Comment the independent walker sees.
fn raw_comment(layout: &Layout) -> Option<String> {
    let text = if let Some(atoms) = &layout.mp4 {
        atoms.comment()
    } else if let Some(flac) = &layout.flac {
        flac.vorbis_comment()
            .ok()
            .flatten()
            .and_then(|vc| vc.first_comment())
    } else {
        match (&layout.id3v2, &layout.second_id3v2) {
            (Some(first), Some(second)) => merged_id3(first, second).target_comment(),
            (first, _) => first.as_ref().and_then(Id3v2Layout::target_comment),
        }
        .map(|(_, _, text)| text)
    };
    text.filter(|t| !t.trim().is_empty())
}

/// The Comment frames of two ID3 chunks as lofty merges them on read: the
/// first tag's frames, then each of the second's, replacing an earlier one
/// with the same language and description. Only `COMM` frames are kept,
/// since only they matter for the Comment.
fn merged_id3(first: &Id3v2Layout, second: &Id3v2Layout) -> Id3v2Layout {
    let mut frames: Vec<_> = first
        .frames
        .iter()
        .filter(|f| f.comment().is_some())
        .cloned()
        .collect();
    for frame in &second.frames {
        let Some((key, _)) = frame.comment() else {
            continue;
        };
        if let Some(i) = frames
            .iter()
            .position(|f| f.comment().is_some_and(|(k, _)| k == key))
        {
            frames.remove(i);
        }
        frames.push(frame.clone());
    }
    Id3v2Layout {
        frames,
        ..first.clone()
    }
}

/// The tags as the scanner reads them (tolerant lofty parse). For MP3 only
/// the ID3v2 tag counts, because that is the tag Overtone writes.
pub(crate) fn scanner_view(path: &Path, layout: &Layout) -> Result<TrackTags, AudioError> {
    if layout.container == Container::Mp3 {
        return super::read::mp3_id3v2_tags(path);
    }
    // The tolerant read reports no tags when lofty can't parse them, which
    // would hide what a write is about to change.
    if layout.container == Container::Mp4 {
        return Ok(read_with(path, scan_options())?.tags);
    }
    Ok(read_tolerant(path)?.tags)
}

/// Checks everything `write_comment` checks before writing, and returns
/// the file's layout and the scanner's view of its tags.
pub(crate) fn prepare(path: &Path) -> Result<(Layout, TrackTags), AudioError> {
    let container = writable_container(path)?;
    let layout = preflight(path, container)?;
    let tags = scanner_view(path, &layout).map_err(|err| match err {
        AudioError::TagRead { message, .. } => {
            refused(path, format!("its tags can't be read: {message}"))
        }
        other => other,
    })?;
    let raw = raw_comment(&layout);
    if raw != tags.comment {
        return Err(refused(
            path,
            format!(
                "two tag readers disagree about its Comment ({raw:?} vs {:?})",
                tags.comment
            ),
        ));
    }
    Ok((layout, tags))
}

/// Writes `new_comment` into the file's Comment field (`None` or blank
/// removes it), for MP3, WAV, AIFF (ID3v2), FLAC (Vorbis `COMMENT`), and
/// M4A (`©cmt`).
///
/// A copy is written next to the original with only the Comment frame or
/// field rebuilt; every other byte is copied as is. Before the copy
/// replaces the original it must pass a frame-by-frame comparison with an
/// independent walker, an ID3 version check, a byte comparison of the audio
/// payload, and a re-read of tags and stream properties. Any failure leaves
/// the original untouched and returns an error naming the failed check.
/// When the Comment already has the requested value, nothing is written.
pub fn write_comment(
    roots: &ProtectedRoots,
    path: &Path,
    new_comment: Option<&str>,
) -> Result<WriteOutcome, AudioError> {
    let new_comment = new_comment.filter(|text| !text.trim().is_empty());
    if new_comment.is_some_and(|text| text.contains('\0')) {
        return Err(refused(path, "the new Comment contains a NUL character"));
    }
    roots.check(path)?;
    let read = FileStamp::of(path)?;
    let (layout, tags) = prepare(path)?;
    if tags.comment.as_deref() == new_comment {
        return Ok(WriteOutcome::Unchanged);
    }
    let mut expected_tags = tags;
    expected_tags.comment = new_comment.map(str::to_string);
    let report = transact_edit(
        roots,
        path,
        &read,
        &layout,
        &splice::CommentEdit(new_comment),
        VerifyTarget::Comment(new_comment),
        |reread| {
            if reread == &expected_tags {
                Ok(())
            } else {
                Err(format!(
                    "tags changed: expected {expected_tags:?}, read back {reread:?}"
                ))
            }
        },
    )?;
    Ok(WriteOutcome::Written(report))
}

/// Writes an edited copy via `editor`, verifies it with `target`, checks that
/// the re-read tags satisfy `check_reread` and stream properties did not
/// change, and atomically replaces `original`.
pub(crate) fn transact_edit(
    roots: &ProtectedRoots,
    original: &Path,
    stamp: &FileStamp,
    layout: &Layout,
    editor: &dyn Editor,
    target: VerifyTarget<'_>,
    check_reread: impl Fn(&TrackTags) -> Result<(), String>,
) -> Result<WriteReport, AudioError> {
    let properties = read_with(original, scan_options().read_tags(false))?.properties;
    let file_type = detect(original)?;

    let mut failure: Option<AudioError> = None;
    let mut report = None;
    let result = overtone_fs::edit_via_copy(roots, original, stamp, |temp| {
        let verified = (|| {
            splice::write_edited(original, layout, temp, editor)
                .map_err(|err| refused(original, format!("couldn't write the copy: {}", err.0)))?;
            meta::carry_over(original, temp)?;

            let temp_layout = raw::inspect(temp, layout.container).map_err(|err| {
                failed(
                    original,
                    "structure",
                    format!("the edited copy doesn't walk cleanly: {}", err.0),
                )
            })?;
            let report = Verifier {
                original_path: original,
                original: layout,
                temp_path: temp,
                temp: &temp_layout,
                target,
            }
            .run()?;

            let reread = scanner_view(temp, &temp_layout)
                .map_err(|err| failed(original, "re-read", err.to_string()))?;
            check_reread(&reread).map_err(|detail| failed(original, "re-read", detail))?;

            let reread_properties = read_as(temp, file_type, scan_options().read_tags(false))
                .map_err(|err| failed(original, "re-read", err.to_string()))?
                .properties;
            if reread_properties != properties {
                return Err(failed(
                    original,
                    "re-read",
                    format!(
                        "stream properties changed: {properties:?} became {reread_properties:?}"
                    ),
                ));
            }
            Ok(report)
        })();
        match verified {
            Ok(r) => {
                report = Some(r);
                Ok(())
            }
            Err(err) => {
                let message = err.to_string();
                failure = Some(err);
                Err(FsError::io(temp, std::io::Error::other(message)))
            }
        }
    });
    match (result, failure) {
        (Ok(()), _) => Ok(report.unwrap_or_default()),
        (Err(_), Some(err)) => Err(err),
        (Err(err), None) => Err(err.into()),
    }
}
