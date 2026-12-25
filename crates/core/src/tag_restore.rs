//! Putting recorded originals back into a file, one field's failure never
//! holding up the others.

use std::path::Path;

use overtone_audio::tags::{
    FieldEdit, Original, WriteOutcome, read_metadata, reads_as, restore_originals, restore_values,
    write_comment,
};
use overtone_fs::ProtectedRoots;
use overtone_library::Library;
use overtone_model::{MetadataField, TrackId};

use crate::tags::{Done, Failure, core, is_as_scanned, refresh};

/// One field with a snapshot.
struct Snapshot {
    field: MetadataField,
    /// The value the scanner read.
    value: Option<String>,
    /// What the file stored, which snapshots from earlier versions lack.
    original: Option<Original>,
}

#[derive(Default)]
struct Progress {
    written: bool,
    restored: Vec<MetadataField>,
    failed: Vec<(MetadataField, Failure)>,
    /// Fields put back from the scanner's value although their stored form
    /// was recorded, and why.
    approximate: Vec<(MetadataField, String)>,
}

/// Restores whichever of `fields` have a snapshot, and forgets the snapshots
/// of those that are back.
pub(crate) fn restore_fields(
    library: &mut Library,
    id: TrackId,
    fields: &[MetadataField],
    roots: &ProtectedRoots,
) -> Result<Done, Failure> {
    let track = library.track(id).map_err(core)?;
    let mut snapshots = Vec::new();
    for field in fields {
        if let Some(snapshot) = library.tag_snapshot(id, field.as_str()).map_err(core)? {
            let original = library
                .tag_original_raw(id, field.as_str())
                .map_err(core)?
                .and_then(|raw| Original::decode(&raw))
                .filter(|original| original.field() == *field);
            snapshots.push(Snapshot {
                field: *field,
                value: snapshot.original_value,
                original,
            });
        }
    }
    if snapshots.is_empty() {
        return Ok(Done::Unchanged);
    }
    let path = Path::new(&track.path);
    let as_scanned = is_as_scanned(&track);
    let mut progress = Progress::default();

    let (exact, mut by_value): (Vec<&Snapshot>, Vec<&Snapshot>) =
        snapshots.iter().partition(|s| s.original.is_some());
    let skipped = restore_exact(roots, path, &exact, &mut progress);
    for (field, reason) in skipped {
        if let Some(snapshot) = exact.iter().find(|s| s.field == field) {
            by_value.push(snapshot);
            progress.approximate.push((field, reason));
        }
    }
    restore_by_value(roots, path, &by_value, &mut progress);

    if progress.written {
        refresh(library, &track, as_scanned)?;
    }
    for field in &progress.restored {
        library
            .clear_tag_snapshot(id, field.as_str())
            .map_err(core)?;
    }
    report(progress)
}

/// Writes the recorded bytes back, all at once, or one by one if that fails.
/// Returns the fields whose bytes no longer fit the file.
fn restore_exact(
    roots: &ProtectedRoots,
    path: &Path,
    snapshots: &[&Snapshot],
    progress: &mut Progress,
) -> Vec<(MetadataField, String)> {
    let originals: Vec<Original> = snapshots
        .iter()
        .filter_map(|s| s.original.clone())
        .collect();
    if originals.is_empty() {
        return Vec::new();
    }
    match restore_originals(roots, path, &originals) {
        Ok(done) => {
            progress.written |= matches!(done.outcome, WriteOutcome::Written(_));
            progress.restored.extend(
                originals
                    .iter()
                    .map(Original::field)
                    .filter(|field| !done.skipped.iter().any(|(f, _)| f == field)),
            );
            done.skipped
        }
        Err(err) if originals.len() == 1 => {
            progress.failed.push((originals[0].field(), core(err)));
            Vec::new()
        }
        Err(_) => snapshots
            .iter()
            .flat_map(|s| restore_exact(roots, path, std::slice::from_ref(s), progress))
            .collect(),
    }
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
    if progress.failed.is_empty() && progress.approximate.is_empty() {
        return Ok(if progress.written {
            Done::Written
        } else {
            Done::Unchanged
        });
    }
    // One problem with the whole file, such as a structure that can't be
    // written, is reported as it is.
    if progress.restored.is_empty()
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
    parts.extend(progress.approximate.iter().map(|(field, reason)| {
        format!(
            "restored {} from the value Overtone read, not byte for byte: {reason}",
            name(*field)
        )
    }));
    if !progress.failed.is_empty() && !progress.restored.is_empty() {
        parts.push("the other fields are restored".to_string());
    }
    Err(Failure {
        code: "restore_incomplete".into(),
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
    use crate::tags::{
        CommentChange, apply_vibe_mirroring, modified_millis, restore_original_comments,
    };
    use crate::writeback::{
        apply_tag_writes, plan_tag_writes, restore_original_tags, tracks_with_original_tags,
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
            ("release_date", "2015-06-04T07:00:00Z"),
            ("label", "Theirs"),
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
        for (field, value) in [("bpm", "fast"), ("label", "Theirs")] {
            temp.library
                .record_tag_snapshot(id, field, Some(value))
                .expect("record");
        }
        let report = restore_original_tags(&mut temp.library, &[id], &ProtectedRoots::none());
        let [failure] = report.failed.as_slice() else {
            panic!("{report:?}");
        };
        assert_eq!(failure.code, "restore_incomplete");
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
        assert_eq!(temp.library.tag_snapshot(id, "label").expect("get"), None);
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
}
