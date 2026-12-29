use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, Metadata};
use std::path::{Component, Path, PathBuf};

use overtone_fs::{FsError, ProtectedRoots};
use overtone_library::Library;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::UsbProfile;
use crate::CoreError;

const MANIFEST: &str = ".overtone-usb.json";
const LOCK: &str = ".overtone-usb.lock";
const VERSION: u32 = 1;

pub(super) fn refusal(message: impl Into<String>) -> CoreError {
    CoreError::ExportRefused(message.into())
}

pub(super) fn destination_root(
    library: &Library,
    profile: &UsbProfile,
    roots: &ProtectedRoots,
) -> Result<PathBuf, CoreError> {
    let input = Path::new(&profile.folder);
    let root = input
        .canonicalize()
        .map_err(|err| FsError::io(input, err))?;
    if !root.is_dir() || !input.is_absolute() {
        return Err(refusal("Choose an existing destination folder."));
    }
    if (crate::players::external_mount_path(input) || crate::players::external_mount_path(&root))
        && !crate::players::probe_managed_volume(&root).is_some_and(|volume| volume.external)
    {
        return Err(refusal(
            "Connect the destination drive and choose its mounted folder.",
        ));
    }
    roots.check(&root)?;
    for indexed in library.roots()? {
        let indexed = Path::new(&indexed.path);
        let canonical = indexed
            .canonicalize()
            .unwrap_or_else(|_| indexed.to_path_buf());
        if root.starts_with(&canonical) || canonical.starts_with(&root) {
            return Err(refusal(
                "Choose a destination outside your indexed music folders.",
            ));
        }
    }
    Ok(root)
}

pub(super) fn lock(root: &Path, roots: &ProtectedRoots) -> Result<(File, RootId), CoreError> {
    let root_id = RootId::read(root)?;
    let path = root.join(LOCK);
    let _ = regular_file(&path)?;
    roots.check(&path)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|err| FsError::io(&path, err))?;
    file.try_lock()
        .map_err(|err| refusal(format!("Couldn't lock the destination folder: {err}")))?;
    Ok((file, root_id))
}

pub(super) fn folded(name: &str) -> String {
    name.to_lowercase().nfc().collect()
}

fn valid_relative(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.starts_with('.')
                && !segment.contains(['\\', ':'])
                && !segment.chars().any(char::is_control)
        })
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn metadata(path: &Path) -> Result<Option<Metadata>, CoreError> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(found)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(FsError::io(path, err).into()),
    }
}

fn regular_file(path: &Path) -> Result<bool, CoreError> {
    match metadata(path)? {
        Some(found) if found.is_file() => Ok(true),
        Some(_) => Err(refusal(format!(
            "Expected a regular file at {}.",
            path.display()
        ))),
        None => Ok(false),
    }
}

pub(super) fn ensure_directory(
    root: &Path,
    dir: &Path,
    create: Option<&ProtectedRoots>,
) -> Result<bool, CoreError> {
    let relative = dir
        .strip_prefix(root)
        .map_err(|_| refusal("The export path left the destination."))?;
    let mut current = root.to_path_buf();
    for part in relative.components() {
        let Component::Normal(part) = part else {
            return Err(refusal("The export path contains an invalid folder."));
        };
        current.push(part);
        match metadata(&current)? {
            Some(found) if found.is_dir() => {}
            Some(_) => {
                return Err(refusal(format!(
                    "Expected a regular folder at {}.",
                    current.display()
                )));
            }
            None => match create {
                None => return Ok(false),
                Some(roots) => {
                    roots.check(&current)?;
                    fs::create_dir(&current).map_err(|err| FsError::io(&current, err))?;
                }
            },
        }
    }
    Ok(true)
}

pub(super) fn digest(path: &Path) -> Result<String, CoreError> {
    let mut hash = blake3::Hasher::new();
    let file = File::open(path).map_err(|err| FsError::io(path, err))?;
    hash.update_reader(file)
        .map_err(|err| FsError::io(path, err))?;
    Ok(hash.finalize().to_hex().to_string())
}

/// The bytes currently on the drive. Callers decide how to handle a missing
/// or externally replaced file. Never read via a destination symlink.
pub(super) fn observe(root: &Path, relative: &str) -> Result<Option<String>, CoreError> {
    if !valid_relative(relative) {
        return Err(refusal(
            "The export manifest contains an invalid relative path.",
        ));
    }
    let path = root.join(relative);
    if !ensure_directory(root, path.parent().expect("file has a parent"), None)?
        || !regular_file(&path)?
    {
        return Ok(None);
    }
    digest(&path).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    /// Stable identity across metadata changes within a layout and format.
    pub owner: String,
    pub path: String,
    pub input: String,
    pub content: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    record: Record,
    previous: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    version: u32,
    pub records: BTreeMap<String, Record>,
    pending: Option<Pending>,
    #[serde(skip)]
    recovered: bool,
    #[serde(skip)]
    pub root_id: RootId,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(super) struct RootId {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

impl RootId {
    fn read(root: &Path) -> Result<Self, CoreError> {
        let metadata = fs::symlink_metadata(root).map_err(|err| FsError::io(root, err))?;
        if !metadata.is_dir() {
            return Err(refusal("The destination folder has changed."));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            Ok(Self {
                device: metadata.dev(),
                inode: metadata.ino(),
            })
        }
        #[cfg(not(unix))]
        Ok(Self {})
    }
}

impl Manifest {
    pub fn read(root: &Path) -> Result<Self, CoreError> {
        let root_id = RootId::read(root)?;
        let path = root.join(MANIFEST);
        if !regular_file(&path)? {
            return Ok(Self {
                version: VERSION,
                records: BTreeMap::new(),
                pending: None,
                recovered: false,
                root_id,
            });
        }
        let bytes = fs::read(&path).map_err(|err| FsError::io(&path, err))?;
        let mut manifest: Self = serde_json::from_slice(&bytes)
            .map_err(|err| refusal(format!("Couldn't read {}: {err}", path.display())))?;
        manifest.root_id = root_id;
        let mut paths = HashSet::new();
        if manifest.version != VERSION
            || manifest.records.iter().any(|(owner, record)| {
                owner != &record.owner
                    || !valid_relative(&record.path)
                    || !paths.insert(folded(&record.path))
            })
            || manifest.pending.as_ref().is_some_and(|pending| {
                let record = &pending.record;
                !valid_relative(&record.path)
                    || match manifest.records.get(&record.owner) {
                        Some(previous) => {
                            previous.path != record.path
                                || (pending.previous.is_some()
                                    && pending.previous.as_ref() != Some(&previous.content))
                        }
                        None => pending.previous.is_some() || paths.contains(&folded(&record.path)),
                    }
            })
        {
            return Err(refusal(format!(
                "The export manifest at {} has an unsupported version or invalid entries.",
                path.display()
            )));
        }
        if let Some(pending) = manifest.pending.take() {
            let observed = observe(root, &pending.record.path).ok().flatten();
            if observed.as_ref() == Some(&pending.record.content)
                || (observed != pending.previous
                    && !manifest.records.contains_key(&pending.record.owner))
            {
                manifest
                    .records
                    .insert(pending.record.owner.clone(), pending.record);
            }
            manifest.recovered = true;
        }
        Ok(manifest)
    }

    pub fn check_root(&self, root: &Path) -> Result<(), CoreError> {
        if self.root_id != RootId::read(root)? {
            return Err(refusal("The destination drive changed during export."));
        }
        Ok(())
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    fn save(&self, root: &Path, roots: &ProtectedRoots) -> Result<(), CoreError> {
        self.check_root(root)?;
        let path = root.join(MANIFEST);
        let _ = regular_file(&path)?;
        let mut data = serde_json::to_vec(self).map_err(|err| refusal(err.to_string()))?;
        data.push(b'\n');
        Ok(overtone_fs::write_atomic_guarded(roots, &path, &data)?)
    }

    pub fn reconcile(&mut self, root: &Path, roots: &ProtectedRoots) -> Result<(), CoreError> {
        if self.recovered {
            self.save(root, roots)?;
            self.recovered = false;
        }
        Ok(())
    }

    pub fn begin(
        &mut self,
        root: &Path,
        roots: &ProtectedRoots,
        record: Record,
        previous: Option<&str>,
    ) -> Result<(), CoreError> {
        debug_assert!(self.pending.is_none());
        self.pending = Some(Pending {
            record,
            previous: previous.map(str::to_string),
        });
        self.save(root, roots)
    }

    pub fn finish(&mut self, root: &Path, roots: &ProtectedRoots) -> Result<(), CoreError> {
        let pending = self
            .pending
            .as_ref()
            .expect("install begins with a journal entry");
        self.records
            .insert(pending.record.owner.clone(), pending.record.clone());
        self.finish_save(root, roots)
    }

    fn finish_save(&mut self, root: &Path, roots: &ProtectedRoots) -> Result<(), CoreError> {
        let pending = self.pending.take();
        if let Err(err) = self.save(root, roots) {
            self.pending = pending;
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(content: &[u8]) -> Record {
        Record {
            owner: "track".into(),
            path: "Track.aiff".into(),
            input: "input".into(),
            content: blake3::hash(content).to_hex().to_string(),
        }
    }

    #[test]
    fn recovers_a_write_interrupted_on_either_side_of_publication() {
        let drive = tempfile::tempdir().unwrap();
        let root = drive.path();
        let roots = ProtectedRoots::none();
        let finished = record(b"new copy");
        Manifest::read(root)
            .unwrap()
            .begin(root, &roots, finished.clone(), None)
            .unwrap();

        let manifest = Manifest::read(root).unwrap();
        assert!(manifest.records.is_empty(), "retry when no bytes made it");
        assert!(!manifest.has_pending());

        fs::write(root.join(&finished.path), b"new copy").unwrap();
        let mut manifest = Manifest::read(root).unwrap();
        assert_eq!(manifest.records["track"].content, finished.content);
        manifest.reconcile(root, &roots).unwrap();
        assert!(!Manifest::read(root).unwrap().recovered);
    }

    #[test]
    fn interrupted_write_keeps_unrecognized_bytes_as_a_conflict() {
        let drive = tempfile::tempdir().unwrap();
        let root = drive.path();
        let roots = ProtectedRoots::none();
        let finished = record(b"new copy");
        Manifest::read(root)
            .unwrap()
            .begin(root, &roots, finished.clone(), None)
            .unwrap();
        fs::write(root.join(&finished.path), b"bytes changed elsewhere").unwrap();

        let mut manifest = Manifest::read(root).unwrap();
        assert_eq!(manifest.records["track"].content, finished.content);
        manifest.reconcile(root, &roots).unwrap();
        assert_eq!(
            fs::read(root.join(&finished.path)).unwrap(),
            b"bytes changed elsewhere"
        );
    }

    #[test]
    fn refuses_manifest_paths_outside_the_drive_and_concurrent_writers() {
        let drive = tempfile::tempdir().unwrap();
        let root = drive.path();
        let roots = ProtectedRoots::none();
        let first = lock(root, &roots).unwrap();
        assert!(lock(root, &roots).is_err());
        drop(first);
        assert!(lock(root, &roots).is_ok());

        let mut manifest = Manifest::read(root).unwrap();
        let invalid = Record {
            path: "../Track.aiff".into(),
            ..record(b"audio")
        };
        manifest.records.insert(invalid.owner.clone(), invalid);
        manifest.save(root, &roots).unwrap();
        assert!(Manifest::read(root).is_err());
    }
}
