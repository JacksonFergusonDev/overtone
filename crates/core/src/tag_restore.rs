//! Writing previewed tag values, recording what each write changes, and
//! putting it back, one field's failure never holding up the others.

use std::path::Path;

use overtone_audio::AudioError;
use overtone_audio::tags::{
    FieldEdit, FieldState, Original, WriteOutcome, capture_fields, read_metadata, reads_as,
    restore_originals, restore_values, shown_value, write_comment,
};
use overtone_fs::ProtectedRoots;
use overtone_library::Library;
use overtone_model::{ErrorCode, MetadataField, TrackId, TrackTags};

use crate::tags::{Done, Failure, MirrorReport, core, is_as_scanned, record, refresh};

/// Writes one file's previewed values with `write`. The file must still be at
/// `planned_path`, and each of `fields` must still read as the preview's
/// value given with it. The first original of each field is recorded before
/// the write, so [`restore_tracks`] can undo it.
pub(crate) fn write_previewed(
    library: &mut Library,
    id: TrackId,
    planned_path: &str,
    fields: &[(MetadataField, Option<&str>)],
    write: impl FnOnce(&Path) -> Result<WriteOutcome, AudioError>,
) -> Result<Done, Failure> {
    let track = library.track(id).map_err(core)?;
    if track.path != planned_path {
        return Err(Failure {
            code: ErrorCode::StalePreview,
            message: format!("{planned_path} moved since the preview"),
        });
    }
    let path = Path::new(&track.path);
    let tags = read_metadata(path).map_err(core)?.tags;
    let mut current = Vec::new();
    for (field, before) in fields {
        let value = field.file_value(&tags);
        if shown_value(path, *field, value.clone()).as_deref() != *before {
            let what = match field {
                MetadataField::Comment => "the Comment",
                _ => field.as_str(),
            };
            return Err(Failure {
                code: ErrorCode::StalePreview,
                message: format!(
                    "{what} in {planned_path} changed since the preview; preview again"
                ),
            });
        }
        current.push((*field, value));
    }
    let (before, added) = record_before(library, id, path, &current)?;
    // Asked right before the write, so a file replaced while the originals
    // were being recorded is hashed again.
    let as_scanned = is_as_scanned(&track);
    let outcome = write(path);
    // Snapshots this write added are dropped again if nothing got written, so
    // only files Overtone changed are offered for restoring.
    if !matches!(outcome, Ok(WriteOutcome::Written(_))) {
        for field in &added {
            library.clear_tag_snapshot(id, *field).map_err(core)?;
        }
    }
    let outcome = outcome.map_err(core)?;
    if matches!(outcome, WriteOutcome::Written(_)) {
        record_after(library, id, path, &before)?;
    }
    refresh(library, &track, as_scanned)?;
    Ok(match outcome {
        WriteOutcome::Written(_) => Done::Written,
        WriteOutcome::Unchanged => Done::Unchanged,
    })
}

/// Takes a snapshot of each field before a write, unless there is one.
/// Returns what the file holds, for [`record_after`], and the fields this
/// added a snapshot for.
fn record_before(
    library: &Library,
    id: TrackId,
    path: &Path,
    fields: &[(MetadataField, Option<String>)],
) -> Result<(Vec<FieldState>, Vec<MetadataField>), Failure> {
    let names: Vec<MetadataField> = fields.iter().map(|(field, _)| *field).collect();
    let states = capture_fields(path, &names).map_err(core)?;
    let mut added = Vec::new();
    for (field, value) in fields {
        let original = Original::new(*field).encode();
        if library
            .record_tag_original(id, *field, value.as_deref(), &original)
            .map_err(core)?
        {
            added.push(*field);
        }
    }
    Ok((states, added))
}

/// Records what the write that followed [`record_before`] changed. A file
/// that can't be read back keeps its earlier records, so a restore leaves
/// what it can't account for.
fn record_after(
    library: &Library,
    id: TrackId,
    path: &Path,
    before: &[FieldState],
) -> Result<(), Failure> {
    let fields: Vec<MetadataField> = before.iter().map(FieldState::field).collect();
    let Ok(after) = capture_fields(path, &fields) else {
        return Ok(());
    };
    for (before, after) in before.iter().zip(&after) {
        let field = before.field();
        let original = library
            .tag_original_raw(id, field)
            .map_err(core)?
            .and_then(|raw| Original::decode(&raw));
        if let Some(mut original) = original {
            original.record(before, after);
            library
                .update_tag_original_raw(id, field, &original.encode())
                .map_err(core)?;
        }
    }
    Ok(())
}

/// What a snapshot knows about the file's stored form.
enum Stored {
    /// From an earlier version of Overtone, which recorded only the value.
    Nothing,
    Unreadable,
    Known(Original),
}

/// One field with a snapshot.
struct Snapshot {
    field: MetadataField,
    /// The value the scanner read before the first write.
    value: Option<String>,
    stored: Stored,
}

impl Snapshot {
    fn original(&self) -> Option<&Original> {
        match &self.stored {
            Stored::Known(original) => Some(original),
            Stored::Nothing | Stored::Unreadable => None,
        }
    }
}

#[derive(Default)]
struct Progress {
    written: bool,
    restored: Vec<MetadataField>,
    failed: Vec<(MetadataField, Failure)>,
    /// Fields put back from the scanner's value although their stored form
    /// was recorded, and why.
    approximate: Vec<(MetadataField, String)>,
    /// Fields left as they are, with why and what they held before.
    kept: Vec<(MetadataField, String, Option<String>)>,
}

/// Restores `fields` on each track with [`restore_fields`]. One track failing
/// never stops the others.
pub(crate) fn restore_tracks(
    library: &mut Library,
    track_ids: &[TrackId],
    fields: &[MetadataField],
    roots: &ProtectedRoots,
) -> MirrorReport {
    let mut report = MirrorReport::default();
    for id in track_ids {
        let path = library
            .track(*id)
            .map_or_else(|_| String::new(), |t| t.path);
        let result = restore_fields(library, *id, fields, roots);
        record(&mut report, *id, &path, result);
    }
    report
}

/// Restores whichever of `fields` have a snapshot, and forgets the snapshots
/// of those that are back.
fn restore_fields(
    library: &mut Library,
    id: TrackId,
    fields: &[MetadataField],
    roots: &ProtectedRoots,
) -> Result<Done, Failure> {
    let track = library.track(id).map_err(core)?;
    let mut snapshots = Vec::new();
    for &field in fields {
        if let Some(snapshot) = library.tag_snapshot(id, field).map_err(core)? {
            let stored = match library.tag_original_raw(id, field).map_err(core)? {
                None => Stored::Nothing,
                Some(raw) => Original::decode(&raw)
                    .filter(|original| original.field() == field)
                    .map_or(Stored::Unreadable, Stored::Known),
            };
            snapshots.push(Snapshot {
                field,
                value: snapshot.original_value,
                stored,
            });
        }
    }
    if snapshots.is_empty() {
        return Ok(Done::Unchanged);
    }
    let path = Path::new(&track.path);
    let as_scanned = is_as_scanned(&track);
    let mut progress = Progress::default();

    let exact: Vec<&Snapshot> = snapshots
        .iter()
        .filter(|s| s.original().is_some())
        .collect();
    let mut by_value: Vec<&Snapshot> = snapshots
        .iter()
        .filter(|s| s.original().is_none())
        .collect();
    for snapshot in &by_value {
        if matches!(snapshot.stored, Stored::Unreadable) {
            progress.approximate.push((
                snapshot.field,
                "what the file held was saved in a form Overtone can't read".into(),
            ));
        }
    }
    let unrestored = restore_exact(roots, path, &exact, &mut progress);
    by_value.extend(sort_out(path, &exact, unrestored, &mut progress));
    restore_by_value(roots, path, &by_value, &mut progress);

    if progress.written {
        refresh(library, &track, as_scanned)?;
    }
    for field in &progress.restored {
        library.clear_tag_snapshot(id, *field).map_err(core)?;
    }
    report(progress)
}

/// Fields the exact restore didn't put back.
#[derive(Default)]
struct Unrestored {
    /// Changed by another program, so their saved bytes stay out.
    kept: Vec<(MetadataField, String)>,
    /// Saved bytes that don't fit the file.
    by_value: Vec<(MetadataField, String)>,
}

/// Writes the recorded bytes back, all at once, or one by one if that fails.
fn restore_exact(
    roots: &ProtectedRoots,
    path: &Path,
    snapshots: &[&Snapshot],
    progress: &mut Progress,
) -> Unrestored {
    let originals: Vec<Original> = snapshots
        .iter()
        .filter_map(|s| s.original().cloned())
        .collect();
    let mut unrestored = Unrestored::default();
    if originals.is_empty() {
        return unrestored;
    }
    match restore_originals(roots, path, &originals) {
        Ok(done) => {
            progress.written |= matches!(done.outcome, WriteOutcome::Written(_));
            unrestored.kept = done.kept;
            unrestored.by_value = done.by_value;
            let left = |field| {
                unrestored
                    .kept
                    .iter()
                    .chain(&unrestored.by_value)
                    .any(|(f, _)| *f == field)
            };
            progress.restored.extend(
                originals
                    .iter()
                    .map(Original::field)
                    .filter(|field| !left(*field)),
            );
        }
        Err(err) if originals.len() == 1 => {
            progress.failed.push((originals[0].field(), core(err)));
        }
        Err(_) => {
            for snapshot in snapshots {
                let one = restore_exact(roots, path, std::slice::from_ref(snapshot), progress);
                unrestored.kept.extend(one.kept);
                unrestored.by_value.extend(one.by_value);
            }
        }
    }
    unrestored
}

/// The value the scanner reads for `field`.
fn scanned(field: MetadataField, tags: &TrackTags) -> Option<String> {
    match field {
        MetadataField::Comment => tags.comment.clone(),
        _ => field.file_value(tags),
    }
}

/// Decides what happens to the fields the exact restore left. One whose
/// saved bytes don't fit, and that still reads as Overtone wrote it, is
/// returned to be restored by value. Anything else has changed since, and
/// stays.
fn sort_out<'a>(
    path: &Path,
    snapshots: &[&'a Snapshot],
    unrestored: Unrestored,
    progress: &mut Progress,
) -> Vec<&'a Snapshot> {
    let mut by_value = Vec::new();
    if unrestored.kept.is_empty() && unrestored.by_value.is_empty() {
        return by_value;
    }
    let now = read_metadata(path).map(|metadata| metadata.tags);
    let left = unrestored
        .kept
        .into_iter()
        .map(|(field, reason)| (field, reason, false))
        .chain(
            unrestored
                .by_value
                .into_iter()
                .map(|(field, reason)| (field, reason, true)),
        );
    for (field, reason, unfit) in left {
        let Some(&snapshot) = snapshots.iter().find(|s| s.field == field) else {
            continue;
        };
        let now = now.as_ref().ok().map(|tags| scanned(field, tags));
        let written = snapshot.original().and_then(Original::written_value);
        // Where the stored form can't be compared, reading as before is
        // enough. Elsewhere it isn't: a date can change within its year.
        if (unfit || written.is_none()) && now.as_ref() == Some(&snapshot.value) {
            progress.restored.push(field);
            continue;
        }
        let untouched = now
            .as_ref()
            .zip(written)
            .is_some_and(|(now, written)| now.as_deref() == written);
        if unfit && untouched {
            progress.approximate.push((field, reason));
            by_value.push(snapshot);
        } else {
            let reason = if unfit {
                format!("{reason}, and the value differs from what Overtone wrote")
            } else {
                reason
            };
            progress.kept.push((field, reason, snapshot.value.clone()));
        }
    }
    by_value
}

/// Writes the values the scanner read back, the same way. Comment goes
/// through its own writer.
fn restore_by_value(
    roots: &ProtectedRoots,
    path: &Path,
    snapshots: &[&Snapshot],
    progress: &mut Progress,
) {
    if snapshots.is_empty() {
        return;
    }
    let outcome = match snapshots {
        [one] if one.field == MetadataField::Comment => {
            write_comment(roots, path, one.value.as_deref())
        }
        _ if snapshots.iter().any(|s| s.field == MetadataField::Comment) => {
            for snapshot in snapshots {
                restore_by_value(roots, path, std::slice::from_ref(snapshot), progress);
            }
            return;
        }
        _ => read_metadata(path).and_then(|metadata| {
            // Only fields that differ from their originals are rewritten, so
            // the rest keep their exact bytes.
            let changed: Vec<FieldEdit> = snapshots
                .iter()
                .filter(|s| !reads_as(s.field, &metadata.tags, s.value.as_deref()))
                .map(|s| FieldEdit {
                    field: s.field,
                    value: s.value.clone(),
                })
                .collect();
            if changed.is_empty() {
                Ok(WriteOutcome::Unchanged)
            } else {
                restore_values(roots, path, &changed)
            }
        }),
    };
    match outcome {
        Ok(outcome) => {
            progress.written |= matches!(outcome, WriteOutcome::Written(_));
            progress.restored.extend(snapshots.iter().map(|s| s.field));
        }
        Err(err) => match snapshots {
            [one] => progress.failed.push((one.field, core(err))),
            _ => {
                for snapshot in snapshots {
                    restore_by_value(roots, path, std::slice::from_ref(snapshot), progress);
                }
            }
        },
    }
}

fn name(field: MetadataField) -> String {
    field.as_str().replace('_', " ")
}

/// The track's outcome: an error that says what didn't come back, unless
/// everything did.
fn report(mut progress: Progress) -> Result<Done, Failure> {
    progress
        .approximate
        .retain(|(field, _)| progress.restored.contains(field));
    let untroubled = progress.approximate.is_empty() && progress.kept.is_empty();
    if progress.failed.is_empty() && untroubled {
        return Ok(if progress.written {
            Done::Written
        } else {
            Done::Unchanged
        });
    }
    // One problem with the whole file, such as a structure that can't be
    // written, is reported as it is.
    if progress.restored.is_empty()
        && untroubled
        && let Some((_, first)) = progress.failed.first()
        && progress
            .failed
            .iter()
            .all(|(_, f)| f.message == first.message)
    {
        let (_, failure) = progress.failed.swap_remove(0);
        return Err(failure);
    }
    let mut parts: Vec<String> = progress
        .failed
        .iter()
        .map(|(field, failure)| format!("couldn't restore {}: {}", name(*field), failure.message))
        .collect();
    parts.extend(progress.kept.iter().map(|(field, reason, value)| {
        let before = value
            .as_ref()
            .map_or_else(|| "nothing".to_string(), |v| format!("\"{v}\""));
        format!(
            "left {} as it is: {reason} (it held {before} before Overtone's write)",
            name(*field)
        )
    }));
    parts.extend(progress.approximate.iter().map(|(field, reason)| {
        format!(
            "restored {} from the value Overtone read, not byte for byte: {reason}",
            name(*field)
        )
    }));
    let complete = progress.failed.is_empty() && progress.kept.is_empty();
    if !complete && !progress.restored.is_empty() {
        parts.push("the other fields are restored".to_string());
    }
    let code = if progress.restored.is_empty() && !progress.kept.is_empty() {
        ErrorCode::ChangedSince
    } else {
        ErrorCode::RestoreIncomplete
    };
    Err(Failure {
        code,
        message: parts.join("; "),
    })
}

#[cfg(test)]
#[path = "../../audio/tests/common/mod.rs"]
#[allow(clippy::duplicate_mod)]
mod files;

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use overtone_audio::tags::raw::{self, Container};
    use overtone_library::ScannedTrack;
    use overtone_testkit::{Fixture, Signal, TempLibrary};

    use super::files::m4a::{M4a, atom, data, itunes_item, text_item};
    use super::files::{flac_with_blocks, id3_tag, mp3, text, vorbis_block};
    use super::*;
    use crate::modified_millis;
    use crate::tags::{CommentChange, apply_vibe_mirroring, restore_original_comments};
    use crate::writeback::{
        FieldWrite, TagWritePlan, apply_tag_writes, plan_tag_writes, restore_original_tags,
        tracks_with_original_tags,
    };

    fn add(temp: &mut TempLibrary, path: &Path) -> TrackId {
        let metadata = read_metadata(path).expect("read");
        let stat = fs::metadata(path).expect("stat");
        temp.library
            .upsert_scanned(&ScannedTrack {
                path: path.display().to_string(),
                file_size: stat.len(),
                modified_at: modified_millis(&stat),
                audio_hash: Some("audio".into()),
                properties: metadata.properties,
                tags: metadata.tags,
                embedded: metadata.embedded,
            })
            .expect("upsert")
            .0
    }

    fn m4a(items: Vec<Vec<u8>>) -> (TempLibrary, TrackId, PathBuf) {
        let mut temp = TempLibrary::new();
        let path = temp.dir.path().join("a.m4a");
        fs::write(&path, M4a::with_items(items).build()).expect("write");
        let id = add(&mut temp, &path);
        (temp, id, path)
    }

    /// A FLAC holding `values`, written as a file could already have them.
    fn flac(values: &[(MetadataField, &str)]) -> (TempLibrary, TrackId, PathBuf) {
        let mut temp = TempLibrary::new();
        let signal = Signal {
            seconds: 0.2,
            ..Signal::cd(16_000.0)
        };
        let path = temp.add_fixture("tone", &signal, Fixture::Flac { bits: 16 });
        let edits: Vec<FieldEdit> = values
            .iter()
            .map(|(field, value)| FieldEdit {
                field: *field,
                value: Some((*value).to_string()),
            })
            .collect();
        restore_values(&ProtectedRoots::none(), &path, &edits).expect("seed");
        let id = add(&mut temp, &path);
        (temp, id, path)
    }

    fn write_mine(temp: &mut TempLibrary, id: TrackId, values: &[(MetadataField, &str)]) {
        for (field, value) in values {
            temp.library
                .set_user_field(id, *field, Some(value))
                .expect("set");
        }
        let plan = plan_tag_writes(&temp.library, &[id]).expect("plan");
        let report = apply_tag_writes(
            &mut temp.library,
            &plan,
            &ProtectedRoots::none(),
            None,
            &|_| {},
        );
        assert_eq!(report.written, vec![id], "{:?}", report.failed);
    }

    #[test]
    fn m4a_values_the_scanner_shortens_come_back_byte_for_byte() {
        let (mut temp, id, path) = m4a(vec![
            text_item(b"\xa9day", "2019-05-01T07:00:00Z"),
            text_item(b"\xa9grp", ""),
            text_item(b"\xa9alb", "Album "),
            text_item(b"\xa9cmt", " "),
        ]);
        let original = fs::read(&path).expect("read");
        let roots = ProtectedRoots::none();
        write_mine(
            &mut temp,
            id,
            &[
                (MetadataField::Year, "1987"),
                (MetadataField::Grouping, "Rollers"),
                (MetadataField::Album, "Compilation"),
            ],
        );
        let comment = CommentChange {
            track_id: id,
            path: path.display().to_string(),
            before: None,
            after: Some("#warmup".into()),
        };
        let report = apply_vibe_mirroring(&mut temp.library, &[comment], &roots);
        assert_eq!(report.written, vec![id], "{:?}", report.failed);

        let report = restore_original_tags(&mut temp.library, &[id], &roots);
        assert_eq!(report.written, vec![id], "{:?}", report.failed);
        let report = restore_original_comments(&mut temp.library, &[id], &roots);
        assert_eq!(report.written, vec![id], "{:?}", report.failed);
        assert_eq!(fs::read(&path).expect("read"), original);
    }

    #[test]
    fn an_unreadable_value_shows_in_the_preview_and_comes_back() {
        let (mut temp, id, path) = m4a(vec![
            text_item(b"\xa9day", "June 2015"),
            atom(b"\xa9cmt", &data(0, b"binary")),
        ]);
        let original = fs::read(&path).expect("read");
        let roots = ProtectedRoots::none();
        temp.library
            .set_user_field(id, MetadataField::Year, Some("1987"))
            .expect("set");
        let plan = plan_tag_writes(&temp.library, &[id]).expect("plan");
        assert_eq!(plan[0].changes[0].before.as_deref(), Some("June 2015"));
        let report = apply_tag_writes(&mut temp.library, &plan, &roots, None, &|_| {});
        assert_eq!(report.written, vec![id], "{:?}", report.failed);

        let comment = CommentChange {
            track_id: id,
            path: path.display().to_string(),
            before: Some("(a value Overtone can't read)".into()),
            after: Some("#warmup".into()),
        };
        let report = apply_vibe_mirroring(&mut temp.library, &[comment], &roots);
        assert_eq!(report.written, vec![id], "{:?}", report.failed);

        restore_original_tags(&mut temp.library, &[id], &roots);
        restore_original_comments(&mut temp.library, &[id], &roots);
        assert_eq!(fs::read(&path).expect("read"), original);
    }

    /// Full dates, padding, and repeated values, which the scanner reads as
    /// something shorter.
    #[test]
    fn a_restore_brings_back_what_the_file_held_not_what_was_read() {
        let mut temp = TempLibrary::new();
        let block = vorbis_block(
            "vendor",
            &[
                "RELEASEDATE=2015-06-04T07:00:00Z",
                "DATE=2015-06-04T07:00:00",
                "ARTIST=  Spaced  ",
                "ARTIST=Second",
                "BPM= 174.00 ",
            ],
        );
        let path = flac_with_blocks(temp.dir.path(), "a.flac", &[(4, block), (1, vec![0; 512])]);
        let original = fs::read(&path).expect("read");
        let id = add(&mut temp, &path);
        write_mine(
            &mut temp,
            id,
            &[
                (MetadataField::ReleaseDate, "2001"),
                (MetadataField::Year, "2001"),
                (MetadataField::Artist, "Mine"),
                (MetadataField::Label, "My label"),
                (MetadataField::Bpm, "128"),
                (MetadataField::Key, "8A"),
            ],
        );
        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        assert_eq!(report.written, vec![id], "{:?}", report.failed);
        assert_eq!(fs::read(&path).expect("read"), original);
    }

    /// Snapshots from before the stored form was kept hold only the value.
    #[test]
    fn an_older_snapshot_restores_its_value_even_with_an_unusual_date() {
        let (mut temp, id, path) = flac(&[
            (MetadataField::ReleaseDate, "1999"),
            (MetadataField::Label, "Mine"),
        ]);
        for (field, value) in [
            (MetadataField::ReleaseDate, "2015-06-04T07:00:00Z"),
            (MetadataField::Label, "Theirs"),
        ] {
            temp.library
                .record_tag_snapshot(id, field, Some(value))
                .expect("record");
        }
        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        assert_eq!(report.written, vec![id], "{:?}", report.failed);
        let tags = read_metadata(&path).expect("read").tags;
        assert_eq!(
            (tags.release_date.as_deref(), tags.label.as_deref()),
            (Some("2015-06-04T07:00:00Z"), Some("Theirs"))
        );
    }

    #[test]
    fn a_field_that_cannot_be_restored_does_not_hold_up_the_others() {
        let (mut temp, id, path) = flac(&[(MetadataField::Label, "Mine")]);
        for (field, value) in [
            (MetadataField::Bpm, "fast"),
            (MetadataField::Label, "Theirs"),
        ] {
            temp.library
                .record_tag_snapshot(id, field, Some(value))
                .expect("record");
        }
        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        let [failure] = report.failed.as_slice() else {
            panic!("{report:?}");
        };
        assert_eq!(failure.code, ErrorCode::RestoreIncomplete);
        assert!(
            failure.message.starts_with("couldn't restore bpm: ")
                && failure.message.ends_with("; the other fields are restored"),
            "{}",
            failure.message
        );
        assert_eq!(
            read_metadata(&path).expect("read").tags.label.as_deref(),
            Some("Theirs")
        );
        // The one that failed is still offered.
        assert_eq!(
            tracks_with_original_tags(&temp.library).expect("list"),
            vec![id]
        );
        assert_eq!(
            temp.library
                .tag_snapshot(id, MetadataField::Label)
                .expect("get"),
            None
        );
    }

    #[test]
    fn a_converted_tag_gets_the_value_back_and_says_so() {
        let mut temp = TempLibrary::new();
        let dir = temp.dir.path().to_path_buf();
        let path = mp3(
            &dir,
            "a.mp3",
            &id3_tag(4, &[("TIT2", 0, text("Old "))], 512),
        );
        let id = add(&mut temp, &path);
        write_mine(&mut temp, id, &[(MetadataField::Title, "Mine")]);
        // Another program rewrites the tag as ID3v2.3.
        mp3(
            &dir,
            "a.mp3",
            &id3_tag(3, &[("TIT2", 0, text("Mine"))], 512),
        );

        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        let [failure] = report.failed.as_slice() else {
            panic!("{report:?}");
        };
        assert!(
            failure.message.contains("not byte for byte")
                && failure.message.contains("ID3v2.4 to ID3v2.3"),
            "{}",
            failure.message
        );
        let tag = raw::inspect(&path, Container::Mp3)
            .expect("walk")
            .id3v2
            .expect("tag");
        assert_eq!(tag.frames[0].body, text("Old"));
        assert!(
            tracks_with_original_tags(&temp.library)
                .expect("list")
                .is_empty()
        );
    }

    #[test]
    fn labels_and_bpms_held_twice_both_come_back() {
        let (mut temp, id, path) = m4a(vec![
            itunes_item("LABEL", "Metalheadz"),
            itunes_item("publisher", "Metalheadz Ltd"),
            super::files::m4a::tmpo_item(87),
            itunes_item("BPM", "174"),
        ]);
        let original = fs::read(&path).expect("read");
        temp.library
            .set_user_field(id, MetadataField::Label, None)
            .expect("clear");
        write_mine(&mut temp, id, &[(MetadataField::Bpm, "128")]);
        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        assert_eq!(report.written, vec![id], "{:?}", report.failed);
        assert_eq!(fs::read(&path).expect("read"), original);
    }

    #[test]
    fn a_converted_tag_that_was_also_retitled_is_left_alone() {
        let mut temp = TempLibrary::new();
        let dir = temp.dir.path().to_path_buf();
        let path = mp3(&dir, "a.mp3", &id3_tag(4, &[("TIT2", 0, text("Old"))], 512));
        let id = add(&mut temp, &path);
        write_mine(&mut temp, id, &[(MetadataField::Title, "Mine")]);
        mp3(
            &dir,
            "a.mp3",
            &id3_tag(3, &[("TIT2", 0, text("Theirs"))], 512),
        );
        let theirs = fs::read(&path).expect("read");

        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        assert_eq!(report.failed[0].code, ErrorCode::ChangedSince, "{report:?}");
        assert_eq!(fs::read(&path).expect("read"), theirs);
    }

    /// A FLAC holding these Vorbis entries.
    fn flac_holding(temp: &TempLibrary, entries: &[&str]) -> PathBuf {
        let block = vorbis_block("vendor", entries);
        flac_with_blocks(temp.dir.path(), "b.flac", &[(4, block), (1, vec![0; 512])])
    }

    fn entries(path: &Path) -> Vec<String> {
        let mut entries: Vec<String> = raw::inspect(path, Container::Flac)
            .expect("walk")
            .flac
            .expect("flac")
            .vorbis_comment()
            .expect("parse")
            .expect("block")
            .entries
            .iter()
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect();
        entries.sort();
        entries
    }

    #[test]
    fn a_restore_undoes_only_what_overtone_wrote() {
        let mut temp = TempLibrary::new();
        let path = flac_holding(&temp, &["LABEL=Old", "TITLE=Old", "ARTIST=Old"]);
        let id = add(&mut temp, &path);
        write_mine(&mut temp, id, &[(MetadataField::Label, "First")]);
        write_mine(
            &mut temp,
            id,
            &[
                (MetadataField::Label, "Last"),
                (MetadataField::Title, "Mine"),
                (MetadataField::Artist, "Mine"),
            ],
        );
        // Another program retitles the file and adds an organization.
        flac_holding(
            &temp,
            &[
                "LABEL=Last",
                "TITLE=Theirs",
                "ARTIST=Mine",
                "ORGANIZATION=Theirs",
            ],
        );

        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        let [failure] = report.failed.as_slice() else {
            panic!("{report:?}");
        };
        assert_eq!(failure.code, ErrorCode::RestoreIncomplete);
        assert!(
            failure
                .message
                .starts_with("left title as it is: another program changed it")
                && failure.message.contains("\"Old\""),
            "{}",
            failure.message
        );
        assert_eq!(
            entries(&path),
            [
                "ARTIST=Old",
                "LABEL=Old",
                "ORGANIZATION=Theirs",
                "TITLE=Theirs"
            ]
        );
        // Only the kept field is still on record.
        assert_eq!(
            temp.library
                .tag_snapshot(id, MetadataField::Label)
                .expect("get"),
            None
        );
        assert!(
            temp.library
                .tag_snapshot(id, MetadataField::Title)
                .expect("get")
                .is_some()
        );

        // Nothing else to do, and it says why.
        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        assert_eq!(report.failed[0].code, ErrorCode::ChangedSince);

        // Put back by hand, it counts as restored.
        flac_holding(&temp, &["TITLE=Old"]);
        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        assert_eq!(report.unchanged, vec![id], "{:?}", report.failed);
        assert!(
            tracks_with_original_tags(&temp.library)
                .expect("list")
                .is_empty()
        );
    }

    fn mirror(temp: &mut TempLibrary, id: TrackId, path: &Path, comment: &str) {
        let before = read_metadata(path).expect("read").tags.comment;
        let change = CommentChange {
            track_id: id,
            path: path.display().to_string(),
            before,
            after: Some(comment.into()),
        };
        let report = apply_vibe_mirroring(&mut temp.library, &[change], &ProtectedRoots::none());
        assert_eq!(report.written, vec![id], "{:?}", report.failed);
    }

    #[test]
    fn a_comment_mirrored_twice_restores_unless_changed_since() {
        for theirs in [false, true] {
            let mut temp = TempLibrary::new();
            let path = flac_holding(&temp, &["COMMENT=Old"]);
            let id = add(&mut temp, &path);
            mirror(&mut temp, id, &path, "#one");
            mirror(&mut temp, id, &path, "#two");
            let extra = if theirs {
                "COMMENT=Theirs"
            } else {
                "COMMENT=#two"
            };
            flac_holding(&temp, &[extra, "DESCRIPTION=Added"]);
            let report =
                restore_original_comments(&mut temp.library, &[id], &ProtectedRoots::none());
            let kept = if theirs { "Theirs" } else { "Old" };
            assert_eq!(
                entries(&path),
                [format!("COMMENT={kept}"), "DESCRIPTION=Added".into()]
            );
            assert_eq!(report.failed.len(), usize::from(theirs), "{report:?}");
        }
    }

    #[test]
    fn a_later_change_that_reads_the_same_keeps_the_record() {
        let mut temp = TempLibrary::new();
        let path = flac_holding(&temp, &["DATE=2015-06-04"]);
        let id = add(&mut temp, &path);
        write_mine(&mut temp, id, &[(MetadataField::Year, "1987")]);
        flac_holding(&temp, &["DATE=2015-01-01"]);

        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        assert_eq!(report.failed[0].code, ErrorCode::ChangedSince, "{report:?}");
        assert_eq!(entries(&path), ["DATE=2015-01-01"]);
        assert!(
            temp.library
                .tag_snapshot(id, MetadataField::Year)
                .expect("get")
                .is_some()
        );
    }

    #[test]
    fn a_snapshot_whose_write_never_happened_clears_quietly() {
        let mut temp = TempLibrary::new();
        let path = flac_holding(&temp, &["TITLE=Old"]);
        let id = add(&mut temp, &path);
        let title = [(MetadataField::Title, Some("Old".into()))];
        assert!(record_before(&temp.library, id, &path, &title).is_ok());
        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        assert_eq!(report.unchanged, vec![id], "{:?}", report.failed);
        assert!(
            tracks_with_original_tags(&temp.library)
                .expect("list")
                .is_empty()
        );
    }

    #[test]
    fn a_saved_form_that_cannot_be_read_is_reported() {
        let (mut temp, id, path) = m4a(vec![text_item(b"\xa9grp", "Old ")]);
        write_mine(&mut temp, id, &[(MetadataField::Grouping, "Mine")]);
        assert!(
            temp.library
                .update_tag_original_raw(id, MetadataField::Grouping, "{}")
                .expect("damage")
        );
        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        let [failure] = report.failed.as_slice() else {
            panic!("{report:?}");
        };
        assert!(
            failure.message.contains("restored grouping from the value")
                && failure.message.contains("can't read"),
            "{}",
            failure.message
        );
        assert_eq!(
            read_metadata(&path).expect("read").tags.grouping.as_deref(),
            Some("Old")
        );
    }

    #[test]
    fn one_field_that_fails_the_checks_does_not_hold_up_the_others() {
        let (mut temp, id, path) = m4a(vec![
            text_item(b"\xa9grp", "Old"),
            text_item(b"\xa9alb", "Old"),
        ]);
        write_mine(
            &mut temp,
            id,
            &[
                (MetadataField::Grouping, "Mine"),
                (MetadataField::Album, "Mine"),
            ],
        );
        // An album record that would put back a broken item.
        let raw = temp
            .library
            .tag_original_raw(id, MetadataField::Album)
            .expect("get")
            .expect("raw");
        let mut raw: serde_json::Value = serde_json::from_str(&raw).expect("json");
        raw["written"]["changes"][0]["before"][0]["bytes"] = "00".into();
        temp.library
            .update_tag_original_raw(id, MetadataField::Album, &raw.to_string())
            .expect("damage");

        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        let [failure] = report.failed.as_slice() else {
            panic!("{report:?}");
        };
        assert!(
            failure.message.starts_with("couldn't restore album: "),
            "{}",
            failure.message
        );
        let tags = read_metadata(&path).expect("read").tags;
        assert_eq!(
            (tags.grouping.as_deref(), tags.album.as_deref()),
            (Some("Old"), Some("Mine"))
        );
    }

    /// The two callers of the shared write sequence, by a field each writes.
    const CALLERS: [MetadataField; 2] = [MetadataField::Comment, MetadataField::Grouping];

    /// Writes one previewed value through the caller that handles `field`.
    fn apply(
        temp: &mut TempLibrary,
        id: TrackId,
        path: &Path,
        field: MetadataField,
        (before, after): (Option<&str>, Option<&str>),
        roots: &ProtectedRoots,
    ) -> MirrorReport {
        let path = path.display().to_string();
        let (before, after) = (before.map(str::to_string), after.map(str::to_string));
        if field == MetadataField::Comment {
            let change = CommentChange {
                track_id: id,
                path,
                before,
                after,
            };
            return apply_vibe_mirroring(&mut temp.library, &[change], roots);
        }
        let plan = TagWritePlan {
            track_id: id,
            path,
            changes: vec![FieldWrite {
                field,
                before,
                after,
                note: None,
            }],
        };
        apply_tag_writes(&mut temp.library, &[plan], roots, None, &|_| {})
    }

    /// A FLAC whose Comment and Grouping are both "Old".
    fn holding_old() -> (TempLibrary, TrackId, PathBuf) {
        let mut temp = TempLibrary::new();
        let path = flac_holding(&temp, &["COMMENT=Old", "GROUPING=Old"]);
        let id = add(&mut temp, &path);
        (temp, id, path)
    }

    /// The recorded original of a field that held a value.
    fn original(temp: &TempLibrary, id: TrackId, field: MetadataField) -> Option<String> {
        temp.library
            .tag_snapshot(id, field)
            .expect("get")
            .map(|snapshot| snapshot.original_value.expect("held a value"))
    }

    fn holds(path: &Path, field: MetadataField) -> Option<String> {
        scanned(field, &read_metadata(path).expect("read").tags)
    }

    fn protecting(path: &Path) -> ProtectedRoots {
        ProtectedRoots::new([path.parent().expect("dir").to_path_buf()])
    }

    /// Runs SQL on the library from a second connection, for triggers that
    /// make one of its statements fail.
    fn sql(temp: &TempLibrary, sql: &str) {
        rusqlite::Connection::open(&temp.library_path)
            .and_then(|db| db.execute_batch(sql))
            .expect("sql");
    }

    #[test]
    fn a_write_that_does_not_match_its_preview_touches_nothing() {
        for (field, label) in CALLERS.into_iter().zip(["the Comment", "grouping"]) {
            let (mut temp, id, path) = holding_old();
            let bytes = fs::read(&path).expect("read");
            let roots = ProtectedRoots::none();

            let elsewhere = temp.dir.path().join("elsewhere.flac");
            let values = (Some("Old"), Some("New"));
            let report = apply(&mut temp, id, &elsewhere, field, values, &roots);
            assert_eq!(report.failed[0].code, ErrorCode::StalePreview);
            assert_eq!(
                report.failed[0].message,
                format!("{} moved since the preview", elsewhere.display())
            );

            let values = (Some("Other"), Some("New"));
            let report = apply(&mut temp, id, &path, field, values, &roots);
            assert_eq!(report.failed[0].code, ErrorCode::StalePreview);
            assert_eq!(
                report.failed[0].message,
                format!(
                    "{label} in {} changed since the preview; preview again",
                    path.display()
                )
            );

            assert_eq!(fs::read(&path).expect("read"), bytes);
            assert_eq!(original(&temp, id, field), None);
        }
    }

    #[test]
    fn a_file_that_cannot_be_recorded_first_is_not_written() {
        for field in CALLERS {
            let (mut temp, id, path) = holding_old();
            // Readable, but not a layout Overtone writes.
            let mut bytes = id3_tag(4, &[], 0);
            bytes.extend(fs::read(&path).expect("read"));
            fs::write(&path, &bytes).expect("write");
            let values = (Some("Old"), Some("New"));
            let report = apply(&mut temp, id, &path, field, values, &ProtectedRoots::none());
            assert_eq!(report.failed[0].code, ErrorCode::WriteRefused, "{report:?}");
            assert_eq!(fs::read(&path).expect("read"), bytes);
            assert_eq!(original(&temp, id, field), None);

            fs::remove_file(&path).expect("remove");
            let report = apply(&mut temp, id, &path, field, values, &ProtectedRoots::none());
            assert_eq!(report.failed.len(), 1, "{report:?}");
            assert_eq!(original(&temp, id, field), None);
        }
    }

    #[test]
    fn a_write_that_changes_nothing_refreshes_the_track_and_offers_no_restore() {
        for field in CALLERS {
            let (mut temp, id, path) = holding_old();
            flac_holding(&temp, &["COMMENT=Old", "GROUPING=Old", "TITLE=Theirs"]);
            let bytes = fs::read(&path).expect("read");
            let values = (Some("Old"), Some("Old"));
            let report = apply(&mut temp, id, &path, field, values, &ProtectedRoots::none());
            assert_eq!(report.unchanged, vec![id], "{report:?}");
            assert_eq!(fs::read(&path).expect("read"), bytes);
            assert_eq!(original(&temp, id, field), None);
            let track = temp.library.track(id).expect("track");
            assert_eq!(track.tags.title.as_deref(), Some("Theirs"));
        }
    }

    #[test]
    fn the_first_original_survives_later_writes_that_fail_or_change_nothing() {
        for field in CALLERS {
            let (mut temp, id, path) = holding_old();
            let none = ProtectedRoots::none();
            let first = (Some("Old"), Some("One"));
            let report = apply(&mut temp, id, &path, field, first, &none);
            assert_eq!(report.written, vec![id], "{report:?}");

            let second = (Some("One"), Some("Two"));
            let report = apply(&mut temp, id, &path, field, second, &protecting(&path));
            assert_eq!(report.failed[0].code, ErrorCode::ProtectedPath);
            assert_eq!(original(&temp, id, field), Some("Old".into()));

            let same = (Some("One"), Some("One"));
            let report = apply(&mut temp, id, &path, field, same, &none);
            assert_eq!(report.unchanged, vec![id], "{report:?}");
            assert_eq!(original(&temp, id, field), Some("Old".into()));

            let report = apply(&mut temp, id, &path, field, second, &none);
            assert_eq!(report.written, vec![id], "{report:?}");
            assert_eq!(original(&temp, id, field), Some("Old".into()));
        }
    }

    #[test]
    fn a_failed_write_drops_only_the_originals_it_added() {
        let (mut temp, id, path) = flac(&[(MetadataField::Label, "Old")]);
        write_mine(&mut temp, id, &[(MetadataField::Label, "One")]);
        for (field, value) in [
            (MetadataField::Label, "Two"),
            (MetadataField::Title, "Mine"),
        ] {
            temp.library
                .set_user_field(id, field, Some(value))
                .expect("set");
        }
        let plan = plan_tag_writes(&temp.library, &[id]).expect("plan");
        assert_eq!(plan[0].changes.len(), 2);
        let report = apply_tag_writes(&mut temp.library, &plan, &protecting(&path), None, &|_| {});
        assert_eq!(report.failed[0].code, ErrorCode::ProtectedPath);
        assert_eq!(
            original(&temp, id, MetadataField::Label),
            Some("Old".into())
        );
        assert_eq!(original(&temp, id, MetadataField::Title), None);
    }

    #[test]
    fn a_write_that_fails_its_checks_drops_only_the_original_it_added() {
        for (field, other) in [(CALLERS[0], CALLERS[1]), (CALLERS[1], CALLERS[0])] {
            let (mut temp, id, path) = holding_old();
            let first = (Some("Old"), Some("One"));
            let report = apply(&mut temp, id, &path, field, first, &ProtectedRoots::none());
            assert_eq!(report.written, vec![id], "{report:?}");

            let result = write_previewed(
                &mut temp.library,
                id,
                &path.display().to_string(),
                &[(field, Some("One")), (other, Some("Old"))],
                |path| {
                    Err(AudioError::VerificationFailed {
                        path: path.to_path_buf(),
                        check: "re-read",
                        detail: "tags changed".into(),
                    })
                },
            );
            let failure = result.err().expect("fails");
            assert_eq!(failure.code, ErrorCode::VerificationFailed);
            assert_eq!(original(&temp, id, field), Some("Old".into()));
            assert_eq!(original(&temp, id, other), None);
        }
    }

    #[test]
    fn a_library_error_after_the_write_keeps_the_original() {
        // Recording what was written fails first, then storing the new tags.
        for table in ["tag_snapshots", "tracks"] {
            for field in CALLERS {
                let (mut temp, id, path) = holding_old();
                sql(
                    &temp,
                    &format!(
                        "CREATE TRIGGER broken BEFORE UPDATE ON {table}
                         BEGIN SELECT RAISE(ABORT, 'broken'); END;"
                    ),
                );
                let values = (Some("Old"), Some("New"));
                let report = apply(&mut temp, id, &path, field, values, &ProtectedRoots::none());
                assert_eq!(report.failed.len(), 1, "{table}: {report:?}");
                assert!(report.failed[0].message.contains("broken"), "{report:?}");
                assert_eq!(holds(&path, field).as_deref(), Some("New"));
                assert_eq!(original(&temp, id, field), Some("Old".into()));
                let stored = temp.library.track(id).expect("track").tags;
                assert_eq!(scanned(field, &stored).as_deref(), Some("Old"));

                if table == "tracks" {
                    sql(&temp, "DROP TRIGGER broken;");
                    let restore = if field == MetadataField::Comment {
                        restore_original_comments
                    } else {
                        restore_original_tags
                    };
                    let report = restore(&mut temp.library, &[id], &ProtectedRoots::none());
                    assert_eq!(report.written, vec![id], "{report:?}");
                    assert_eq!(holds(&path, field).as_deref(), Some("Old"));
                }
            }
        }
    }

    #[test]
    fn a_library_error_while_dropping_an_original_is_the_one_reported() {
        for field in CALLERS {
            let (mut temp, id, path) = holding_old();
            sql(
                &temp,
                "CREATE TRIGGER broken BEFORE DELETE ON tag_snapshots
                 BEGIN SELECT RAISE(ABORT, 'broken'); END;",
            );
            let values = (Some("Old"), Some("New"));
            let report = apply(&mut temp, id, &path, field, values, &protecting(&path));
            assert!(report.failed[0].message.contains("broken"), "{report:?}");
            assert_eq!(holds(&path, field).as_deref(), Some("Old"));
            assert_eq!(original(&temp, id, field), Some("Old".into()));
        }
    }

    #[test]
    fn a_track_that_cannot_be_restored_does_not_stop_the_next() {
        for field in CALLERS {
            let (mut temp, id, path) = holding_old();
            let roots = ProtectedRoots::none();
            let values = (Some("Old"), Some("New"));
            let report = apply(&mut temp, id, &path, field, values, &roots);
            assert_eq!(report.written, vec![id], "{report:?}");

            let restore = if field == MetadataField::Comment {
                restore_original_comments
            } else {
                restore_original_tags
            };
            let unknown = TrackId(999);
            let report = restore(&mut temp.library, &[unknown, id], &roots);
            assert_eq!(report.failed[0].track_id, unknown);
            assert_eq!(report.failed[0].path, "");
            assert_eq!(report.failed[0].code, ErrorCode::NotFound);
            assert_eq!(report.written, vec![id], "{report:?}");
            assert_eq!(holds(&path, field).as_deref(), Some("Old"));
            assert_eq!(original(&temp, id, field), None);
        }
    }
}
