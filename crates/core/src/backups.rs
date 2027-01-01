//! Archive paths chosen in the desktop or CLI go through the same write guard.

use std::path::Path;

use overtone_fs::ProtectedRoots;
use overtone_library::{BackupVerification, Library};

use crate::CoreError;

pub fn export(
    library: &Library,
    path: &Path,
    snapshot: Option<&str>,
    roots: &ProtectedRoots,
) -> Result<BackupVerification, CoreError> {
    match snapshot {
        Some(id) => Ok(library.export_backup_guarded(roots, id, path)?),
        None => Ok(library.export_archive_guarded(roots, path)?),
    }
}

pub fn restore_new(
    archive: &Path,
    library: &Path,
    roots: &ProtectedRoots,
) -> Result<BackupVerification, CoreError> {
    Ok(Library::restore_archive_to_guarded(
        roots, archive, library,
    )?)
}

pub fn import(
    library: &Library,
    library_path: &Path,
    archive: &Path,
    roots: &ProtectedRoots,
) -> Result<BackupVerification, CoreError> {
    roots.check(library_path)?;
    Ok(library.import_archive_guarded(roots, archive)?)
}
