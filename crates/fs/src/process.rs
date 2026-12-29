//! Fail-closed process inspection shared by the DJ software sync crates.
//!
//! Writers refuse to touch live DJ databases while the target application is
//! running. If the operating system refuses process enumeration, helpers here
//! fail closed (reporting the application as running) so writers refuse rather
//! than guess.

use std::path::Path;

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Whether `exe` sits inside a macOS `.app` bundle whose name starts with
/// `bundle_prefix` (case-insensitive).
pub fn is_app_bundle_executable(exe: &Path, bundle_prefix: &str) -> bool {
    let prefix = bundle_prefix.to_lowercase();
    exe.components().any(|component| {
        component.as_os_str().to_str().is_some_and(|part| {
            part.to_lowercase().starts_with(&prefix)
                && Path::new(part)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        })
    })
}

/// Scans running process executable paths once, passing them to `inspect`.
/// Returns `None` when the process list cannot be read or comes back empty
/// (at least the current process must exist whenever enumeration succeeded).
pub fn scan_processes<T>(inspect: impl FnOnce(&mut dyn Iterator<Item = &Path>) -> T) -> Option<T> {
    let mut system = System::new().ok()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
    );
    if system.processes().is_empty() {
        return None;
    }
    let mut exes = system
        .processes()
        .values()
        .filter_map(sysinfo::Process::exe);
    Some(inspect(&mut exes))
}

/// Whether any running process executable matches `predicate`.
///
/// Fails closed: returns `true` when the process list cannot be read, so
/// callers refuse writes rather than guess.
pub fn any_process_matches(predicate: impl Fn(&Path) -> bool) -> bool {
    any_or_fail_closed(scan_processes(|exes| {
        for exe in exes {
            if predicate(exe) {
                return true;
            }
        }
        false
    }))
}

fn any_or_fail_closed(matched: Option<bool>) -> bool {
    matched.unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_app_bundle_prefixes_case_insensitively() {
        assert!(is_app_bundle_executable(
            Path::new("/Applications/Serato DJ Pro.app/Contents/MacOS/Serato DJ Pro"),
            "Serato DJ"
        ));
        assert!(is_app_bundle_executable(
            Path::new("/Applications/rekordbox 7/REKORDBOX.APP/Contents/MacOS/rekordbox"),
            "rekordbox"
        ));
        assert!(!is_app_bundle_executable(
            Path::new("/Users/dj/Serato DJ notes/tool"),
            "Serato DJ"
        ));
        assert!(!is_app_bundle_executable(
            Path::new("/Applications/Serato Studio.app/Contents/MacOS/Serato Studio"),
            "Serato DJ"
        ));
    }

    #[test]
    fn fails_closed_when_process_scan_is_unavailable() {
        assert!(any_or_fail_closed(None));
        assert!(!any_or_fail_closed(Some(false)));
        assert!(any_or_fail_closed(Some(true)));
    }

    #[test]
    fn scan_processes_runs_without_panicking() {
        let _ = any_process_matches(|_| false);
    }
}
