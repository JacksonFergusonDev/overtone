//! Filesystem safety, file naming, audio hashing, and free-space checks for mirror mode.

use std::path::{Path, PathBuf};

use overtone_fs::ProtectedRoots;
use overtone_library::Library;

use super::plan::{MirrorPlan, PlannedDownload};
use crate::CompanionError;

/// Free space to leave on the disk beyond the files being downloaded.
pub const FREE_SPACE_MARGIN_BYTES: u64 = 256 * 1024 * 1024;

/// Free bytes on the disk holding a folder, or `None` if unknown (then the
/// check is skipped).
pub type FreeSpace<'a> = &'a dyn Fn(&Path) -> Option<u64>;

/// The longest file name, in bytes, that every disk takes.
const MAX_NAME_BYTES: usize = 255;

/// Where a download goes until it is complete and checked.
pub(super) fn part_of(root: &Path, job: &PlannedDownload) -> PathBuf {
    root.join(format!(".{}.part", job.audio_hash.replace([':', '/'], "_")))
}

/// Bytes still to come. A partial file from an earlier attempt counts.
pub(super) fn bytes_needed(root: &Path, job: &PlannedDownload) -> u64 {
    let have = part_of(root, job).symlink_metadata().map_or(0, |m| m.len());
    job.file_size.saturating_sub(have)
}

pub(super) fn has_room(free: Option<u64>, bytes: u64) -> bool {
    free.is_none_or(|free| free >= bytes.saturating_add(FREE_SPACE_MARGIN_BYTES))
}

/// Whether everything `plan` downloads into `root` fits on a disk with `free`
/// bytes left (`None` if unknown), with [`FREE_SPACE_MARGIN_BYTES`] to spare. A
/// pass that does not fit downloads nothing.
#[must_use]
pub fn plan_fits(plan: &MirrorPlan, root: &Path, free: Option<u64>) -> bool {
    let bytes = plan
        .superseded
        .iter()
        .map(|(_, job)| job)
        .chain(&plan.download)
        .map(|job| bytes_needed(root, job))
        .sum();
    bytes == 0 || has_room(free, bytes)
}

/// Makes a server's file name safe as a name in the mirror folder: no
/// separators or control characters, no leading dot, not empty.
pub(super) fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_owned();
    if cleaned.is_empty() {
        "track".to_owned()
    } else {
        cleaned
    }
}

/// Names for a file in `dir`, in the order they are tried: its own name, then
/// `name (2)`, `name (3)`, and so on.
fn names(dir: &Path, file_name: &str) -> impl Iterator<Item = PathBuf> {
    let name = safe_file_name(file_name);
    let path = Path::new(&name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("track")
        .to_owned();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map_or_else(String::new, |e| format!(".{e}"));
    let dir = dir.to_path_buf();
    (1..10_000u32).map(move |n| {
        let number = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let room = MAX_NAME_BYTES.saturating_sub(number.len() + ext.len());
        let stem = &stem[..stem.floor_char_boundary(room)];
        dir.join(format!("{stem}{number}{ext}"))
    })
}

/// Whether anything is at `path`, including a link that leads nowhere.
fn taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// The first of [`names`] that does not exist yet.
pub(super) fn free_name(dir: &Path, file_name: &str) -> Option<PathBuf> {
    names(dir, file_name).find(|candidate| !taken(candidate))
}

pub(super) fn hash_of(path: &Path) -> Option<String> {
    overtone_audio_format::hash::hash_payload(path)
        .ok()
        .map(|payload| payload.hash)
}

/// A file in `dir` that already is the download, under one of the names it
/// would get: an earlier pass placed it and stopped before adding it to the
/// library. One that is the copy of another server track doesn't count.
pub(super) fn already_placed(
    lib: &Library,
    dir: &Path,
    job: &PlannedDownload,
) -> Result<Option<PathBuf>, CompanionError> {
    for path in names(dir, &job.file_name).take_while(|path| taken(path)) {
        let same_size = path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == job.file_size);
        if !same_size || hash_of(&path).as_deref() != Some(&job.audio_hash) {
            continue;
        }
        let Ok(path) = path.canonicalize() else {
            continue;
        };
        let linked = match lib.track_by_path(&path.to_string_lossy())? {
            Some(track) => lib.mirror_link_for_track(track.id)?.is_some(),
            None => false,
        };
        if !linked {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// The mirror folder as the system names it, if files may go there. It must
/// exist: a missing folder usually means a disk that is not connected, and
/// creating it would fill the Mac's own disk instead.
pub fn check_mirror_folder(roots: &ProtectedRoots, root: &Path) -> Result<PathBuf, CompanionError> {
    let folder = |reason: String| CompanionError::MirrorFolder {
        path: root.to_path_buf(),
        reason,
    };
    roots.check(root).map_err(|err| folder(err.to_string()))?;
    let canonical = root.canonicalize().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            folder("it does not exist. If it is on a disk of its own, connect the disk".to_owned())
        } else {
            folder(err.to_string())
        }
    })?;
    roots
        .check(&canonical)
        .map_err(|err| folder(err.to_string()))?;
    if !canonical.is_dir() {
        return Err(folder("it is not a folder".to_owned()));
    }
    Ok(canonical)
}

/// Free bytes on the disk that holds `path` (or its nearest existing parent),
/// from the operating system.
#[must_use]
pub fn disk_free_space(path: &Path) -> Option<u64> {
    let mut existing = path;
    while !existing.exists() {
        existing = existing.parent()?;
    }
    let canonical = existing.canonicalize().ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    disks
        .iter()
        .filter(|disk| same_disk(&canonical, disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}

/// Compares devices, not paths: the list leaves out some disks, and by path a
/// folder on one of those looks like it is on the system disk.
#[cfg(unix)]
fn same_disk(path: &Path, mount_point: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let device = |path: &Path| path.metadata().ok().map(|m| m.dev());
    device(path).is_some() && device(path) == device(mount_point)
}

#[cfg(not(unix))]
fn same_disk(path: &Path, mount_point: &Path) -> bool {
    path.starts_with(mount_point)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use overtone_library::MirrorConfig;
    use overtone_model::{AudioProperties, HostId, RemoteTrackId, TrackTags};

    use super::super::plan::plan_mirror;
    use super::*;
    use crate::protocol::{CatalogResponse, CatalogTrack};

    #[test]
    fn a_plan_fits_with_room_to_spare_and_counts_what_is_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = CatalogResponse {
            protocol_version: 1,
            host_id: HostId::new("h"),
            server_rev: 1,
            catalog_epoch: String::new(),
            unchanged: false,
            vibes: Vec::new(),
            tracks: vec![CatalogTrack {
                remote_track_id: RemoteTrackId(1),
                file_name: "1.flac".to_owned(),
                file_size: 10,
                modified_at: 0,
                audio_hash: Some("h".to_owned()),
                properties: AudioProperties::default(),
                tags: TrackTags::default(),
                key_bpm: Vec::new(),
                grid_review: None,
                vibe_slugs: Vec::new(),
                quality: None,
                loudness: None,
                field_overrides: Vec::new(),
                waveform_at: None,
                music_map_at: None,
                added_at: 0,
                missing_since: None,
            }],
        };
        let config = MirrorConfig {
            host_id: HostId::new("h"),
            root: "/m".to_owned(),
            all_tracks: true,
            vibe_slugs: Vec::new(),
            vibe_ids: BTreeMap::new(),
        };
        let plan = plan_mirror(&server, &[], &config, &|_| Vec::new());
        let fits = |free| plan_fits(&plan, dir.path(), free);
        assert!(fits(None) && fits(Some(FREE_SPACE_MARGIN_BYTES + 10)));
        assert!(!fits(Some(FREE_SPACE_MARGIN_BYTES + 9)));
        std::fs::write(dir.path().join(".h.part"), b"123").expect("partial");
        assert!(fits(Some(FREE_SPACE_MARGIN_BYTES + 7)));
        assert!(plan_fits(&MirrorPlan::default(), dir.path(), Some(0)));
    }

    #[test]
    fn a_server_file_name_cannot_leave_the_folder() {
        for name in [
            "../../etc/passwd",
            "..\\evil.flac",
            "/abs/path.flac",
            ".hidden.flac",
            "",
        ] {
            let safe = safe_file_name(name);
            assert!(!safe.contains('/') && !safe.contains('\\'), "{safe}");
            assert!(!safe.starts_with('.') && !safe.is_empty(), "{safe}");
            let dir = Path::new("/mirror");
            assert_eq!(free_name(dir, name).expect("free").parent(), Some(dir));
        }
    }

    // Only where the app runs: a Linux container's root is not a listed disk.
    #[cfg(target_os = "macos")]
    #[test]
    fn free_space_is_known_for_a_folder_on_the_system_disk() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(disk_free_space(dir.path()).is_some_and(|free| free > 0));
        assert!(disk_free_space(&dir.path().join("not/there yet")).is_some());
    }

    #[test]
    fn names_that_are_taken_get_a_number() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.flac"), b"1").expect("write");
        std::fs::write(dir.path().join("a (2).flac"), b"2").expect("write");
        let free = |name: &str| free_name(dir.path(), name).expect("free");
        assert_eq!(free("a.flac"), dir.path().join("a (3).flac"));
        assert_eq!(free("b.flac"), dir.path().join("b.flac"));

        // A link that leads nowhere takes a name too.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/nowhere", dir.path().join("b.flac")).expect("link");
            assert_eq!(free("b.flac"), dir.path().join("b (2).flac"));
        }

        // A name as long as disks allow makes room for its number.
        let long = format!("{}.flac", "é".repeat(125));
        assert_eq!(free(&long), dir.path().join(&long));
        std::fs::write(dir.path().join(&long), b"1").expect("write");
        let numbered = free(&long);
        assert!(numbered.to_string_lossy().ends_with("é (2).flac"));
        std::fs::write(&numbered, b"2").expect("the disk takes the name");
    }

    #[test]
    fn the_folder_must_exist_and_not_be_protected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path().canonicalize().expect("canonical");
        let music = base.join("Music");
        std::fs::create_dir(&music).expect("mkdir");
        let none = ProtectedRoots::none();
        assert_eq!(check_mirror_folder(&none, &music).expect("fine"), music);

        let missing = check_mirror_folder(&none, &base.join("Unplugged"));
        assert!(
            missing
                .expect_err("missing")
                .to_string()
                .contains("connect")
        );
        let file = base.join("file");
        std::fs::write(&file, b"").expect("write");
        check_mirror_folder(&none, &file).expect_err("a file");

        let guarded = ProtectedRoots::new([music.clone()]);
        check_mirror_folder(&guarded, &music).expect_err("protected");
        #[cfg(unix)]
        {
            let link = base.join("link");
            std::os::unix::fs::symlink(&music, &link).expect("link");
            check_mirror_folder(&guarded, &link).expect_err("protected through a link");
        }
    }
}
