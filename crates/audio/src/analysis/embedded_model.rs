//! Installs a compiled Core ML model that is embedded in the binary.
//! Core ML loads compiled models only from disk, so the model's files are
//! written to the temporary directory once per model version.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Differentiates concurrent installs inside the same process (e.g., two
/// threads calling `load` at once), since PID alone matches across threads.
static NEXT_STAGING: AtomicU64 = AtomicU64::new(0);

/// Writes an embedded model to a folder named for its content in the
/// temporary directory, once per model version, and returns that folder.
/// Core ML loads compiled models only from disk.
///
/// Several processes (the app and `ot`) may install at once. Each writes its
/// own staging folder and renames it into place, so the folder is never
/// half written by an installer; it can only lose files to macOS's cleanup
/// of the temporary directory. A complete folder is never removed, so one
/// process can't delete the copy another has just installed and is loading.
pub fn install(name: &str, files: &[(&str, &[u8])]) -> io::Result<PathBuf> {
    install_in(&std::env::temp_dir(), name, files)
}

fn install_in(base: &Path, name: &str, files: &[(&str, &[u8])]) -> io::Result<PathBuf> {
    let mut hasher = blake3::Hasher::new();
    for (file, bytes) in files {
        hasher.update(file.as_bytes());
        hasher.update(bytes);
    }
    let tag = hasher.finalize().to_hex();
    let dir = base.join(format!("overtone-{name}-{}.mlmodelc", &tag[..16]));
    if is_installed(&dir, files) {
        return Ok(dir);
    }
    let seq = NEXT_STAGING.fetch_add(1, Ordering::Relaxed);
    let unique = |kind: &str| {
        base.join(format!(
            "overtone-{name}-{}-{}-{seq}.{kind}",
            &tag[..16],
            std::process::id()
        ))
    };
    let staging = unique("partial");
    let _ = std::fs::remove_dir_all(&staging);
    for (file, bytes) in files {
        let path = staging.join(file);
        std::fs::create_dir_all(path.parent().expect("model files sit in a folder"))?;
        std::fs::write(path, bytes)?;
    }
    for _ in 0..3 {
        match std::fs::rename(&staging, &dir) {
            Ok(()) => return Ok(dir),
            Err(error) => {
                if is_installed(&dir, files) {
                    // Another process installed it first.
                    let _ = std::fs::remove_dir_all(&staging);
                    return Ok(dir);
                }
                if !dir.exists() {
                    let _ = std::fs::remove_dir_all(&staging);
                    return Err(error);
                }
                // An incomplete copy that lost files to cleanup: move it
                // aside (a rename can't take a folder from under a load)
                // and try again.
                let stale = unique("stale");
                let _ = std::fs::remove_dir_all(&stale);
                if std::fs::rename(&dir, &stale).is_ok() {
                    let _ = std::fs::remove_dir_all(&stale);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&staging);
    if is_installed(&dir, files) {
        Ok(dir)
    } else {
        Err(io::Error::other(format!(
            "couldn't install the Core ML model in {}",
            dir.display()
        )))
    }
}

/// Whether `dir` holds exactly `files`. Reading them back costs a few
/// milliseconds once per process and catches a file that kept its size but
/// not its content.
fn is_installed(dir: &Path, files: &[(&str, &[u8])]) -> bool {
    files
        .iter()
        .all(|(file, bytes)| std::fs::read(dir.join(file)).is_ok_and(|disk| disk == *bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: [(&str, &[u8]); 2] = [("metadata.json", b"{}"), ("weights/weight.bin", b"abc")];

    #[test]
    fn install_reuses_a_complete_copy_and_replaces_an_incomplete_one() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let dir = install_in(temp.path(), "test", &FILES).expect("install");
        assert!(is_installed(&dir, &FILES));
        assert_eq!(
            install_in(temp.path(), "test", &FILES).expect("reinstall"),
            dir
        );

        // macOS's cleanup removed one file: the copy is replaced whole.
        std::fs::remove_file(dir.join("metadata.json")).expect("remove");
        assert!(!is_installed(&dir, &FILES));
        assert_eq!(
            install_in(temp.path(), "test", &FILES).expect("repair"),
            dir
        );
        assert!(is_installed(&dir, &FILES));
        // Nothing but the installed model is left behind.
        assert_eq!(std::fs::read_dir(temp.path()).expect("list").count(), 1);
    }

    #[test]
    fn concurrent_threads_install_the_same_model_cleanly() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let dirs: Vec<PathBuf> = std::thread::scope(|scope| {
            (0..8)
                .map(|_| scope.spawn(|| install_in(temp.path(), "test", &FILES).expect("install")))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|handle| handle.join().expect("thread"))
                .collect()
        });
        assert!(dirs.iter().all(|dir| dir == &dirs[0]));
        assert!(is_installed(&dirs[0], &FILES));
        assert_eq!(std::fs::read_dir(temp.path()).expect("list").count(), 1);
    }
}
