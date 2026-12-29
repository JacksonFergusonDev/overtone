//! Detects a running Traktor Pro.
//!
//! Traktor keeps the collection in memory and rewrites `collection.nml`
//! when it quits, so changes written while it runs are lost. Overtone
//! refuses to sync while it runs.
//!
//! What counts as running: a process whose executable name starts with
//! "Traktor" (any case), such as `Traktor Pro 3` or `Traktor Pro 4`, or that
//! lives inside an app bundle named `Traktor*.app` (for example
//! `/Applications/Native Instruments/Traktor Pro 4/Traktor Pro 4.app/Contents/MacOS/Traktor Pro 4`).
//! Crash reporters, agents, and helpers are ignored. The Traktor Pro 3 name
//! and the install layout are unverified against a real install, see
//! `engineering/manual-verification.md`.

use std::path::Path;

use overtone_fs::process::{any_process_matches, is_app_bundle_executable};

const IGNORED: [&str; 3] = ["crash", "agent", "helper"];

/// Whether a process executable belongs to the Traktor app itself.
pub fn is_traktor_executable(exe: &Path) -> bool {
    let file = exe
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(String::new, str::to_lowercase);
    if IGNORED.iter().any(|word| file.contains(word)) {
        return false;
    }
    if file.starts_with("traktor") {
        return true;
    }
    is_app_bundle_executable(exe, "traktor")
}

/// Whether Traktor is running now. Fails closed: reports running when the
/// process list can't be read at all, so writers refuse rather than guess.
pub fn traktor_running() -> bool {
    any_process_matches(is_traktor_executable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_app_executable() {
        for exe in [
            "/Applications/Native Instruments/Traktor Pro 4/Traktor Pro 4.app/Contents/MacOS/Traktor Pro 4",
            "/Applications/Native Instruments/Traktor Pro 3/Traktor Pro 3.app/Contents/MacOS/Traktor Pro 3",
            "/Applications/Traktor Pro 4.app/Contents/MacOS/Other",
            "/opt/traktor",
        ] {
            assert!(is_traktor_executable(Path::new(exe)), "{exe}");
        }
    }

    #[test]
    fn ignores_helpers_and_unrelated_processes() {
        for exe in [
            "/Applications/Native Instruments/Traktor Pro 4/Traktor Pro 4.app/Contents/MacOS/Traktor Crash Reporter",
            "/Library/Application Support/Native Instruments/Hardware/NIHardwareAgent.app/Contents/MacOS/NIHardwareAgent",
            "/Applications/Native Instruments/Traktor Pro 4/Traktor Pro 4.app/Contents/Helpers/TraktorAgent",
            "/usr/bin/vim",
            "/Users/dj/Traktor notes/tool",
        ] {
            assert!(!is_traktor_executable(Path::new(exe)), "{exe}");
        }
    }

    #[test]
    fn process_scan_runs() {
        let _ = traktor_running();
    }
}
