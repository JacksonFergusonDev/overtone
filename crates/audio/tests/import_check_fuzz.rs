//! Runs the import check over every third-party fixture, including the
//! fuzzers' crash and out-of-memory cases, under every extension the check
//! cares about. The check reads untrusted files at scan time, so none may
//! panic or take long. (Allocation by a claimed size can't be measured here:
//! the workspace forbids the unsafe code a counting allocator needs. It is
//! ruled out by `Source::read_up_to`, which never reads past the end of the
//! file, and by the explicit caps in the parsers.)

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use overtone_audio::import_check::check_file;

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("dir") {
        let path = entry.expect("entry").path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if path.is_dir() {
            files(&path, out);
        } else if !(path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
            || name.starts_with("COPYING")
            || name.starts_with("LICENSE"))
        {
            out.push(path);
        }
    }
}

#[test]
fn third_party_files_never_panic_or_hang() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/third_party");
    let mut paths = Vec::new();
    files(&root, &mut paths);
    assert!(paths.len() > 50, "found only {} fixtures", paths.len());
    let dir = tempfile::TempDir::new().expect("dir");
    for path in paths {
        let bytes = std::fs::read(&path).expect("read");
        for ext in ["mp3", "flac", "aiff", "m4a", "wav"] {
            let copy = dir.path().join(format!("copy.{ext}"));
            std::fs::write(&copy, &bytes).expect("write");
            let started = Instant::now();
            // An I/O error is an answer; a panic is not.
            let _ = check_file(&copy);
            let took = started.elapsed();
            assert!(
                took < Duration::from_millis(500),
                "{} as .{ext} took {took:?}",
                path.display()
            );
        }
    }
}
