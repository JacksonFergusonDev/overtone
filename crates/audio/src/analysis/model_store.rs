//! Shared verified model-artifact cache helpers (streaming BLAKE3 check,
//! atomic download, and the lock type each model family holds).

use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Serializes checks and downloads of one family of models, so that concurrent
/// tasks never write the same artifact file at once. Each family has its own
/// lock, because one family's download can take minutes and must not hold up
/// an analysis that needs only another's.
pub(crate) struct FamilyLock(Mutex<()>);

impl FamilyLock {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(()))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, ()> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Whether the file at `path` exists and matches `expected_blake3` (lowercase
/// hex), verified by streaming in 64 KiB chunks.
pub(crate) fn has_hash(path: &Path, expected_blake3: &str) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    hasher.finalize().to_hex().as_str() == expected_blake3
}

/// Writes `bytes` to `dest` via a sibling `.part` file and atomic rename.
pub(crate) fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = part_path(dest);
    let result = fs::write(&tmp, bytes)
        .and_then(|()| fs::rename(&tmp, dest))
        .map_err(|err| format!("failed to write {}: {err}", dest.display()));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Downloads `url` to a temporary file, verifies its streaming BLAKE3 hash,
/// and only then renames it to `dest`. Reports downloaded byte counts to
/// `on_bytes` at most every 250 ms.
pub(crate) fn download_verified(
    url: &str,
    expected_blake3: &str,
    dest: &Path,
    timeout: Duration,
    on_bytes: &dyn Fn(usize),
) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .build()
        .into();
    let response = agent
        .get(url)
        .call()
        .map_err(|err| format!("failed to download {url}: {err}"))?;
    let mut reader = response.into_body().into_reader();
    let tmp = part_path(dest);
    let result = (|| {
        let mut file = fs::File::create(&tmp)
            .map_err(|err| format!("failed to create {}: {err}", tmp.display()))?;
        let mut hasher = blake3::Hasher::new();
        let mut chunk = vec![0_u8; 64 * 1024];
        let mut bytes = 0;
        let mut last_update = Instant::now();
        loop {
            let n = reader
                .read(&mut chunk)
                .map_err(|err| format!("failed to download {url}: {err}"))?;
            if n == 0 {
                break;
            }
            hasher.update(&chunk[..n]);
            file.write_all(&chunk[..n])
                .map_err(|err| format!("failed to write {}: {err}", tmp.display()))?;
            bytes += n;
            if last_update.elapsed() >= Duration::from_millis(250) {
                on_bytes(bytes);
                last_update = Instant::now();
            }
        }
        file.sync_all()
            .map_err(|err| format!("failed to flush {}: {err}", tmp.display()))?;
        let actual = hasher.finalize().to_hex();
        if actual.as_str() != expected_blake3 {
            return Err(format!("downloaded {url} doesn't match its pinned hash"));
        }
        fs::rename(&tmp, dest)
            .map_err(|err| format!("failed to move {} into place: {err}", tmp.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn part_path(dest: &Path) -> std::path::PathBuf {
    let ext = dest.extension().and_then(|e| e.to_str()).unwrap_or("bin");
    dest.with_extension(format!("{ext}.{}.part", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn has_hash_streams_large_files_and_rejects_mismatches() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("artifact.onnx");
        // Larger than one 64 KiB chunk so the streaming loop iterates multiple times.
        let payload: Vec<u8> = (0..200_000_u32).map(|i| (i % 251) as u8).collect();
        let expected = blake3::hash(&payload).to_hex().to_string();

        assert!(!has_hash(&path, &expected));
        write_atomic(&path, &payload).expect("write");
        assert!(has_hash(&path, &expected));
        assert!(!has_hash(
            &path,
            "0000000000000000000000000000000000000000000000000000000000000000"
        ));
    }
}
