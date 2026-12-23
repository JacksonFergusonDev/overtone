//! Atomic file replacement and timestamped backups.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::{FsError, ProtectedRoots};

/// Writes `contents` to `path` atomically: a temporary sibling file is
/// written and flushed to disk, then renamed over the target. Readers see
/// either the old file or the new one, never a partial write. An existing
/// file's permissions are kept.
pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), FsError> {
    write_atomic_guarded(ProtectedRoots::global(), path, contents)
}

/// [`write_atomic`] with explicit protected roots, for tests.
pub fn write_atomic_guarded(
    roots: &ProtectedRoots,
    path: &Path,
    contents: &[u8],
) -> Result<(), FsError> {
    replace_guarded(roots, path, |file| {
        file.write_all(contents)
            .map_err(|source| FsError::io(path, source))
    })
}

/// Replaces `path` atomically with whatever `fill` writes into a fresh
/// temporary file.
pub fn replace_guarded(
    roots: &ProtectedRoots,
    path: &Path,
    fill: impl FnOnce(&mut File) -> Result<(), FsError>,
) -> Result<(), FsError> {
    roots.check(path)?;
    let dir = parent_dir(path);
    let mut temp = tempfile::Builder::new()
        .prefix(".overtone-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .map_err(|source| FsError::io(dir, source))?;
    fill(temp.as_file_mut())?;
    if let Ok(existing) = std::fs::metadata(path) {
        std::fs::set_permissions(temp.path(), existing.permissions())
            .map_err(|source| FsError::io(temp.path(), source))?;
    }
    // On Apple targets `sync_all` issues F_FULLFSYNC, so the data reaches the
    // disk platters rather than only the drive cache.
    temp.as_file()
        .sync_all()
        .map_err(|source| FsError::io(temp.path(), source))?;
    temp.persist(path)
        .map_err(|err| FsError::io(path, err.error))?;
    sync_dir(dir);
    Ok(())
}

/// A file's size and modification time, to tell whether another app changed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

impl FileStamp {
    pub fn of(path: &Path) -> Result<Self, FsError> {
        let metadata = std::fs::metadata(path).map_err(|source| FsError::io(path, source))?;
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

/// Edits a copy of `path` and swaps it in atomically.
///
/// `read` is the file's stamp from before the caller read what the edit is
/// based on. If the file no longer matches it when the copy is ready, another
/// app saved it meanwhile, and the edit fails with [`FsError::Changed`]
/// instead of dropping that change.
///
/// The original is cloned (APFS copy-on-write where available, a plain copy
/// elsewhere) to a temporary sibling, `edit` modifies that copy in place,
/// and the copy is then renamed over the original. If `edit` fails, the
/// original is untouched. Cloning keeps extended attributes and other
/// metadata that a fresh file would lose.
pub fn edit_via_copy(
    roots: &ProtectedRoots,
    path: &Path,
    read: &FileStamp,
    edit: impl FnOnce(&Path) -> Result<(), FsError>,
) -> Result<(), FsError> {
    roots.check(path)?;
    let dir = parent_dir(path);
    let temp = tempfile::Builder::new()
        .prefix(".overtone-")
        .suffix(".tmp")
        .make_in(dir, |temp_path| clone_or_copy(path, temp_path))
        .map_err(|source| FsError::io(path, source))?;
    edit(temp.path())?;
    sync_file(temp.path()).map_err(|source| FsError::io(temp.path(), source))?;
    if FileStamp::of(path)? != *read {
        return Err(FsError::Changed {
            path: path.to_path_buf(),
        });
    }
    temp.persist(path)
        .map_err(|err| FsError::io(path, err.error))?;
    sync_dir(dir);
    Ok(())
}

/// Creates a new file at `path` from whatever `fill` writes to a temporary
/// sibling path (given to `fill` as a path, so another program such as
/// ffmpeg can write it). The temporary file is flushed and then moved into
/// place only if nothing exists at `path` yet: an existing file is never
/// replaced, and a failed `fill` leaves nothing behind.
pub fn create_new_via_temp(
    roots: &ProtectedRoots,
    path: &Path,
    fill: impl FnOnce(&Path) -> Result<(), FsError>,
) -> Result<(), FsError> {
    roots.check(path)?;
    let dir = parent_dir(path);
    let temp = tempfile::Builder::new()
        .prefix(".overtone-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .map_err(|source| FsError::io(dir, source))?
        .into_temp_path();
    fill(&temp)?;
    // Temporary files are created private (0600); a new file should get
    // the usual permissions, so other apps and users can read it. Windows
    // files inherit the folder's access list instead.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o644))
            .map_err(|source| FsError::io(&*temp, source))?;
    }
    sync_file(&temp).map_err(|source| FsError::io(&*temp, source))?;
    place_new(temp, path, |temp, path| temp.persist_noclobber(path))
        .map_err(|source| FsError::io(path, source))?;
    sync_dir(dir);
    Ok(())
}

/// Moves `temp` to `path` unless something is there. `exclusive` is
/// `persist_noclobber`, which uses an exclusive rename or a hard link, so it
/// fails rather than replacing a file that appeared meanwhile. exFAT (most USB
/// drives) and Android's shared storage support neither, so there the name is
/// reserved first.
fn place_new(
    temp: tempfile::TempPath,
    path: &Path,
    exclusive: impl FnOnce(tempfile::TempPath, &Path) -> Result<(), tempfile::PathPersistError>,
) -> std::io::Result<()> {
    match exclusive(temp, path) {
        Ok(()) => Ok(()),
        Err(err) if err.error.kind() == std::io::ErrorKind::AlreadyExists => Err(err.error),
        Err(err) => persist_reserving(err.path, path),
    }
}

/// Copies `source` into a new timestamped folder under `backups_dir` and
/// returns the backup's path. Uses an APFS clone when possible, so backups
/// of large files are instant and take no extra space until either copy
/// changes.
///
/// A clone shares storage with the original, so it protects against bad
/// writes, not against drive failure.
pub fn backup_file(
    roots: &ProtectedRoots,
    source: &Path,
    backups_dir: &Path,
) -> Result<PathBuf, FsError> {
    let folder = backups_dir.join(timestamp_folder_name(std::time::SystemTime::now()));
    roots.check(&folder)?;
    std::fs::create_dir_all(&folder).map_err(|err| FsError::io(&folder, err))?;
    let name = source
        .file_name()
        .ok_or_else(|| FsError::io(source, std::io::Error::other("path has no file name")))?;
    let dest = unique_path(&folder.join(name));
    clone_or_copy(source, &dest).map_err(|err| FsError::io(source, err))?;
    Ok(dest)
}

/// Copies every file in `sources` into one new timestamped folder under
/// `backups_dir`, keeping their names, and returns the folder. For files
/// that only make sense together, such as a SQLite database and its `-wal`.
/// Same cloning behavior as [`backup_file`].
pub fn backup_files(
    roots: &ProtectedRoots,
    sources: &[&Path],
    backups_dir: &Path,
) -> Result<PathBuf, FsError> {
    let folder =
        unique_path(&backups_dir.join(timestamp_folder_name(std::time::SystemTime::now())));
    roots.check(&folder)?;
    std::fs::create_dir_all(&folder).map_err(|err| FsError::io(&folder, err))?;
    for source in sources {
        let name = source
            .file_name()
            .ok_or_else(|| FsError::io(source, std::io::Error::other("path has no file name")))?;
        let dest = unique_path(&folder.join(name));
        clone_or_copy(source, &dest).map_err(|err| FsError::io(source, err))?;
    }
    Ok(folder)
}

/// Clones `from` to the new file `to`, or copies it where cloning isn't
/// supported. Fails if `to` exists.
fn clone_or_copy(from: &Path, to: &Path) -> std::io::Result<()> {
    match reflink_copy::reflink_or_copy(from, to) {
        // Android's security policy answers the clone request itself with
        // "permission denied", which `reflink_or_copy` takes as final.
        Err(err)
            if cfg!(target_os = "android")
                && err.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            copy_new(from, to)
        }
        result => result.map(|_| ()),
    }
}

/// Copies `from` with its permissions to the new file `to`. Fails if `to`
/// exists, and removes a partial copy.
fn copy_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut source = File::open(from)?;
    let mut dest = File::options().write(true).create_new(true).open(to)?;
    let copied = std::io::copy(&mut source, &mut dest)
        .and_then(|_| source.metadata())
        .and_then(|metadata| dest.set_permissions(metadata.permissions()));
    if copied.is_err() {
        drop(dest);
        let _ = std::fs::remove_file(to);
    }
    copied
}

/// Moves `temp` to `path` where neither exclusive renames nor hard links
/// work. Creating an empty file reserves the name atomically, so a file that
/// is already there fails the move instead of being replaced. A crash between
/// the two steps leaves the empty file.
fn persist_reserving(temp: tempfile::TempPath, path: &Path) -> std::io::Result<()> {
    File::options().write(true).create_new(true).open(path)?;
    temp.persist(path).map_err(|err| {
        let _ = std::fs::remove_file(path);
        err.error
    })
}

fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// Flushes a file that another handle or program wrote to disk.
fn sync_file(path: &Path) -> std::io::Result<()> {
    // Windows only flushes through a handle that may write, and elsewhere a
    // read-only file can only be opened for reading.
    let file = if cfg!(windows) {
        File::options().write(true).open(path)?
    } else {
        File::open(path)?
    };
    file.sync_all()
}

/// Flushes a directory entry change (the rename) to disk. Best effort:
/// some filesystems don't support syncing directories.
fn sync_dir(dir: &Path) {
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
}

fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .map_or_else(String::new, |ext| format!(".{}", ext.to_string_lossy()));
    (2..u32::MAX)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|candidate| !candidate.exists())
        .unwrap_or_else(|| path.to_path_buf())
}

/// `YYYY-MM-DD_HH-MM-SS.mmm` in UTC, sortable and safe in file names.
pub(crate) fn timestamp_folder_name(time: std::time::SystemTime) -> String {
    let since_epoch = time
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = since_epoch.as_secs();
    let millis = since_epoch.subsec_millis();
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}_{:02}-{:02}-{:02}.{millis:03}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Converts days since 1970-01-01 to a proleptic Gregorian date
/// (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use tempfile::TempDir;

    use super::*;

    #[test]
    fn writes_new_and_replaces_existing_files() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("a.crate");
        let roots = ProtectedRoots::none();
        write_atomic_guarded(&roots, &path, b"one").expect("write");
        write_atomic_guarded(&roots, &path, b"two").expect("replace");
        assert_eq!(std::fs::read(&path).expect("read"), b"two");
        let leftovers = std::fs::read_dir(dir.path()).expect("list").count();
        assert_eq!(leftovers, 1, "temporary files are cleaned up");
    }

    #[cfg(unix)]
    #[test]
    fn keeps_permissions_of_replaced_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("a.bin");
        std::fs::write(&path, b"old").expect("seed");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        write_atomic_guarded(&ProtectedRoots::none(), &path, b"new").expect("replace");
        let mode = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
    }

    #[test]
    fn refuses_protected_targets_without_touching_them() {
        let dir = TempDir::new().expect("tempdir");
        let protected = dir.path().join("Music");
        std::fs::create_dir(&protected).expect("mkdir");
        let path = protected.join("track.flac");
        std::fs::write(&path, b"original").expect("seed");
        let roots = ProtectedRoots::new([protected]);

        assert!(matches!(
            write_atomic_guarded(&roots, &path, b"bad"),
            Err(FsError::Protected { .. })
        ));
        assert!(matches!(
            edit_via_copy(
                &roots,
                &path,
                &FileStamp::of(&path).expect("stamp"),
                |_| Ok(())
            ),
            Err(FsError::Protected { .. })
        ));
        assert_eq!(std::fs::read(&path).expect("read"), b"original");
    }

    #[test]
    fn edit_via_copy_applies_edits_and_leaves_original_on_failure() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("track.flac");
        std::fs::write(&path, b"original").expect("seed");
        let roots = ProtectedRoots::none();

        let failed = edit_via_copy(
            &roots,
            &path,
            &FileStamp::of(&path).expect("stamp"),
            |temp| {
                std::fs::write(temp, b"half-written").expect("write temp");
                Err(FsError::io(
                    temp,
                    std::io::Error::other("tag writer failed"),
                ))
            },
        );
        assert!(failed.is_err());
        assert_eq!(std::fs::read(&path).expect("read"), b"original");

        edit_via_copy(
            &roots,
            &path,
            &FileStamp::of(&path).expect("stamp"),
            |temp| {
                assert_eq!(std::fs::read(temp).expect("read temp"), b"original");
                std::fs::write(temp, b"edited").map_err(|err| FsError::io(temp, err))
            },
        )
        .expect("edit");
        assert_eq!(std::fs::read(&path).expect("read"), b"edited");
        assert_eq!(std::fs::read_dir(dir.path()).expect("list").count(), 1);
    }

    #[test]
    fn edit_via_copy_keeps_a_change_another_app_made_meanwhile() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("track.flac");
        std::fs::write(&path, b"original").expect("seed");
        let roots = ProtectedRoots::none();
        let stamp = FileStamp::of(&path).expect("stamp");
        let result = edit_via_copy(&roots, &path, &stamp, |temp| {
            std::fs::write(&path, b"saved by Serato").expect("other app");
            std::fs::write(temp, b"edited").map_err(|err| FsError::io(temp, err))
        });
        assert!(matches!(result, Err(FsError::Changed { .. })), "{result:?}");
        assert_eq!(std::fs::read(&path).expect("read"), b"saved by Serato");

        // The same when it was saved between the read and the copy.
        assert!(matches!(
            edit_via_copy(&roots, &path, &stamp, |_| Ok(())),
            Err(FsError::Changed { .. })
        ));
        assert_eq!(std::fs::read_dir(dir.path()).expect("list").count(), 1);
    }

    #[test]
    fn backups_land_in_timestamped_folders_without_overwriting() {
        let dir = TempDir::new().expect("tempdir");
        let source = dir.path().join("collection.nml");
        std::fs::write(&source, b"v1").expect("seed");
        let backups = dir.path().join("backups");
        let roots = ProtectedRoots::none();

        let first = backup_file(&roots, &source, &backups).expect("backup");
        std::fs::write(&source, b"v2").expect("change");
        let second = backup_file(&roots, &source, &backups).expect("backup");
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first).expect("read"), b"v1");
        assert_eq!(std::fs::read(&second).expect("read"), b"v2");
        assert!(first.starts_with(&backups));
    }

    #[test]
    fn backs_up_several_files_into_one_folder() {
        let dir = TempDir::new().expect("tempdir");
        let db = dir.path().join("master.db");
        let wal = dir.path().join("master.db-wal");
        std::fs::write(&db, b"db").expect("seed");
        std::fs::write(&wal, b"wal").expect("seed");
        let backups = dir.path().join("backups");
        let roots = ProtectedRoots::none();
        let folder = backup_files(&roots, &[&db, &wal], &backups).expect("backup");
        assert!(folder.starts_with(&backups));
        assert_eq!(
            std::fs::read(folder.join("master.db")).expect("read"),
            b"db"
        );
        assert_eq!(
            std::fs::read(folder.join("master.db-wal")).expect("read"),
            b"wal"
        );
        let again = backup_files(&roots, &[&db], &backups).expect("backup again");
        assert_ne!(folder, again);

        let protected = ProtectedRoots::new([backups.clone()]);
        assert!(matches!(
            backup_files(&protected, &[&db], &backups),
            Err(FsError::Protected { .. })
        ));
    }

    #[test]
    fn unique_path_appends_a_counter() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("a.crate");
        assert_eq!(unique_path(&path), path);
        std::fs::write(&path, b"").expect("seed");
        assert_eq!(unique_path(&path), dir.path().join("a (2).crate"));
    }

    #[test]
    fn formats_utc_timestamps() {
        assert_eq!(timestamp_folder_name(UNIX_EPOCH), "1970-01-01_00-00-00.000");
        let time = UNIX_EPOCH + Duration::from_millis(1_795_651_200_123);
        assert_eq!(timestamp_folder_name(time), "2026-11-26_00-00-00.123");
        let leap = UNIX_EPOCH + Duration::from_hours(264_384);
        assert_eq!(timestamp_folder_name(leap), "2000-02-29_00-00-00.000");
    }
}

#[cfg(test)]
mod create_new_tests {
    use super::*;

    #[test]
    fn copy_new_keeps_permissions_and_never_replaces() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let from = dir.path().join("a.flac");
        let to = dir.path().join("b.flac");
        std::fs::write(&from, b"audio").expect("seed");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&from, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        }
        copy_new(&from, &to).expect("copy");
        assert_eq!(std::fs::read(&to).expect("read"), b"audio");
        assert_eq!(
            std::fs::metadata(&to).expect("stat").permissions(),
            std::fs::metadata(&from).expect("stat").permissions()
        );

        std::fs::write(&to, b"someone else's").expect("seed");
        let err = copy_new(&from, &to).expect_err("exists");
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&to).expect("read"), b"someone else's");
    }

    #[test]
    fn persist_reserving_moves_once_and_never_replaces() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("out.m4a");
        let temp = |contents: &[u8]| {
            let temp = tempfile::NamedTempFile::new_in(dir.path()).expect("temp");
            std::fs::write(temp.path(), contents).expect("fill");
            temp.into_temp_path()
        };
        persist_reserving(temp(b"first"), &path).expect("move");
        assert_eq!(std::fs::read(&path).expect("read"), b"first");
        let err = persist_reserving(temp(b"second"), &path).expect_err("exists");
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).expect("read"), b"first");
        assert_eq!(std::fs::read_dir(dir.path()).expect("list").count(), 1);
    }

    #[test]
    fn a_disk_without_exclusive_renames_still_gets_the_file_and_never_a_replacement() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("out.flac");
        let place = |contents: &[u8]| {
            let mut temp = tempfile::NamedTempFile::new_in(dir.path()).expect("temp");
            temp.write_all(contents).expect("write");
            // What macOS answers for a file on an exFAT drive (ENOTSUP).
            place_new(temp.into_temp_path(), &path, |path, _| {
                Err(tempfile::PathPersistError {
                    error: std::io::Error::from_raw_os_error(45),
                    path,
                })
            })
        };
        place(b"first").expect("place");
        assert_eq!(std::fs::read(&path).expect("read"), b"first");
        let err = place(b"second").expect_err("exists");
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).expect("read"), b"first");
    }

    #[test]
    fn creates_once_and_never_replaces() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("out.m4a");
        create_new_via_temp(&ProtectedRoots::none(), &path, |temp| {
            std::fs::write(temp, b"first").map_err(|e| FsError::io(temp, e))
        })
        .expect("create");
        assert!(
            create_new_via_temp(&ProtectedRoots::none(), &path, |temp| {
                std::fs::write(temp, b"second").map_err(|e| FsError::io(temp, e))
            })
            .is_err()
        );
        assert_eq!(std::fs::read(&path).expect("read"), b"first");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("stat").permissions().mode();
            assert_eq!(mode & 0o777, 0o644);
        }
        let leftovers = std::fs::read_dir(dir.path()).expect("list").count();
        assert_eq!(leftovers, 1, "no temporary files left behind");
    }
}
