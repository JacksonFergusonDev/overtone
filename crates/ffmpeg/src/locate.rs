//! Finding ffmpeg and checking its version.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use crate::{Ffmpeg, FfmpegError};

/// Environment variable that points Overtone at a specific ffmpeg.
pub const ENV_VAR: &str = "OVERTONE_FFMPEG";

/// Oldest ffmpeg major version Overtone accepts. 9.0 matches the bundled
/// build; older versions such as 6.1 miss FLAC damage in the integrity check.
pub const MIN_MAJOR_VERSION: u32 = 9;

/// Where the ffmpeg in use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Passed to [`Ffmpeg::at`].
    Explicit,
    /// The `OVERTONE_FFMPEG` environment variable.
    Environment,
    /// Bundled next to the running executable (the desktop app's sidecar).
    Bundled,
    /// Found on `PATH` or in a Homebrew folder.
    System,
}

/// Set by [`require_bundled`].
static BUNDLED_ONLY: AtomicBool = AtomicBool::new(false);

/// Makes [`Ffmpeg::locate`] ignore any ffmpeg installed on the system, so an
/// app that ships its own copy never runs an untested version. Only
/// [`ENV_VAR`] still overrides it. Call it once at startup.
pub fn require_bundled() {
    BUNDLED_ONLY.store(true, Ordering::Relaxed);
}

const FALLBACK_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];

pub(crate) fn locate() -> Result<Ffmpeg, FfmpegError> {
    locate_from(
        std::env::var_os(ENV_VAR),
        bundled_path(),
        BUNDLED_ONLY.load(Ordering::Relaxed),
    )
}

fn locate_from(
    override_path: Option<OsString>,
    bundled: Option<PathBuf>,
    bundled_only: bool,
) -> Result<Ffmpeg, FfmpegError> {
    if let Some(path) = override_path.filter(|v| !v.is_empty()) {
        return probe(Path::new(&path), Origin::Environment);
    }
    if let Some(bundled) = bundled {
        return probe(&bundled, Origin::Bundled);
    }
    if bundled_only {
        return Err(FfmpegError::NotBundled);
    }
    system()
}

fn system() -> Result<Ffmpeg, FfmpegError> {
    let path_dirs = std::env::var_os("PATH").map_or_else(Vec::new, |value| {
        std::env::split_paths(&value).collect::<Vec<_>>()
    });
    path_dirs
        .into_iter()
        .chain(FALLBACK_DIRS.iter().map(PathBuf::from))
        .map(|dir| dir.join("ffmpeg"))
        .find(|candidate| is_executable(candidate))
        .map_or(Err(FfmpegError::NotFound), |found| {
            probe(&found, Origin::System)
        })
}

/// The bundled copy's name. It isn't plain `ffmpeg`, because the Linux package
/// puts it in `/usr/bin`, beside the system's own.
const BUNDLED_NAME: &str = "overtone-ffmpeg";

fn bundled_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.join(BUNDLED_NAME);
    is_executable(&candidate).then_some(candidate)
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Windows has no execute bit; any file at the path is taken.
#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Versions already read, by binary path, size, and modification time, so
/// each ffmpeg is spawned for `-version` once per process rather than once
/// per analysis, export, or conversion. Replacing the binary (a Homebrew
/// upgrade) changes its size or time and probes it again. Failures aren't
/// cached, so installing a newer ffmpeg works without a restart.
static PROBED: Mutex<Vec<Probed>> = Mutex::new(Vec::new());

struct Probed {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    version: String,
}

pub(crate) fn probe(path: &Path, origin: Origin) -> Result<Ffmpeg, FfmpegError> {
    let stamp = path.metadata().ok().map(|m| (m.len(), m.modified().ok()));
    if let Some((len, modified)) = stamp
        && let Ok(probed) = PROBED.lock()
        && let Some(hit) = probed
            .iter()
            .find(|p| p.path == path && p.len == len && p.modified == modified)
    {
        return Ok(Ffmpeg {
            path: path.to_path_buf(),
            version: hit.version.clone(),
            origin,
        });
    }
    let ffmpeg = probe_uncached(path, origin)?;
    if let Some((len, modified)) = stamp
        && let Ok(mut probed) = PROBED.lock()
    {
        probed.retain(|p| p.path != path);
        probed.push(Probed {
            path: path.to_path_buf(),
            len,
            modified,
            version: ffmpeg.version.clone(),
        });
    }
    Ok(ffmpeg)
}

fn probe_uncached(path: &Path, origin: Origin) -> Result<Ffmpeg, FfmpegError> {
    let output = Command::new(path)
        .args(["-hide_banner", "-version"])
        .stdin(Stdio::null())
        .output()
        .map_err(|source| FfmpegError::Spawn {
            path: path.to_path_buf(),
            source,
        })?;
    let text = String::from_utf8_lossy(&output.stdout);
    let version = parse_version(&text).ok_or_else(|| FfmpegError::BadOutput {
        input: path.to_path_buf(),
        message: "`-version` printed no version".into(),
    })?;
    if major_version(&version).is_some_and(|major| major < MIN_MAJOR_VERSION) {
        return Err(FfmpegError::TooOld {
            path: path.to_path_buf(),
            found: version,
        });
    }
    Ok(Ffmpeg {
        path: path.to_path_buf(),
        version,
        origin,
    })
}

/// The version word from `ffmpeg version 9.1 Copyright ...`.
fn parse_version(text: &str) -> Option<String> {
    text.lines()
        .next()?
        .strip_prefix("ffmpeg version ")?
        .split_whitespace()
        .next()
        .map(str::to_string)
}

/// The major version of a release (`9.1`, `n7.1.1`). Git snapshots such as
/// `N-117000-g...` have none and are accepted.
fn major_version(version: &str) -> Option<u32> {
    let digits: String = version
        .trim_start_matches('n')
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_release_and_snapshot_versions() {
        assert_eq!(
            parse_version("ffmpeg version 9.1 Copyright (c) 2000-2026").as_deref(),
            Some("9.1")
        );
        assert_eq!(major_version("9.1"), Some(9));
        assert_eq!(major_version("n7.1.1"), Some(7));
        assert_eq!(major_version("N-117000-gabc"), None);
        assert_eq!(parse_version("something else"), None);
    }

    #[test]
    fn too_old_error_explains_how_to_fix_it() {
        assert!(major_version("6.1").is_some_and(|m| m < MIN_MAJOR_VERSION));
        assert!(major_version("8.1.3").is_some_and(|m| m < MIN_MAJOR_VERSION));
        assert!(major_version("9.0.2").is_none_or(|m| m >= MIN_MAJOR_VERSION));
        assert!(major_version("N-117000-gabc").is_none_or(|m| m >= MIN_MAJOR_VERSION));
        let err = FfmpegError::TooOld {
            path: PathBuf::from("/usr/bin/ffmpeg"),
            found: "6.1".into(),
        };
        let message = err.to_string();
        assert!(message.contains("6.1"), "{message}");
        assert!(message.contains("9 or newer"), "{message}");
        assert!(message.contains("PATH"), "{message}");
        assert!(message.contains(ENV_VAR), "{message}");
    }

    #[cfg(unix)]
    #[test]
    fn probe_rejects_old_ffmpeg_and_recovers_after_upgrade() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::TempDir::new().expect("tempdir");
        let stub = dir.path().join("ffmpeg");
        let write_stub = |version: &str| {
            std::fs::write(
                &stub,
                format!("#!/bin/sh\necho 'ffmpeg version {version} Copyright'\n"),
            )
            .expect("write stub");
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755))
                .expect("chmod stub");
        };

        write_stub("6.1");
        assert!(matches!(
            Ffmpeg::at(&stub),
            Err(FfmpegError::TooOld { ref found, .. }) if found == "6.1"
        ));
        assert!(matches!(
            locate_from(Some(stub.clone().into_os_string()), None, false),
            Err(FfmpegError::TooOld { ref found, .. }) if found == "6.1"
        ));

        // Failures aren't cached: upgrading the binary at the same path succeeds.
        write_stub("9.0.2");
        let upgraded = Ffmpeg::at(&stub).expect("upgraded ffmpeg");
        assert_eq!(upgraded.version(), "9.0.2");
        assert_eq!(upgraded.origin(), Origin::Explicit);
    }

    #[test]
    fn explicit_path_that_does_not_exist_fails_cleanly() {
        assert!(matches!(
            Ffmpeg::at(Path::new("/nonexistent/ffmpeg")),
            Err(FfmpegError::Spawn { .. })
        ));
    }

    #[test]
    fn an_app_with_its_own_ffmpeg_never_uses_the_systems() {
        assert!(matches!(
            locate_from(None, None, true),
            Err(FfmpegError::NotBundled)
        ));
        if let Some(ffmpeg) = crate::testing::ffmpeg() {
            let path = ffmpeg.path().to_path_buf();
            let bundled = locate_from(None, Some(path.clone()), true).expect("bundled");
            assert_eq!(bundled.origin(), Origin::Bundled);
            let chosen = locate_from(Some(path.into()), None, true).expect("override");
            assert_eq!(chosen.origin(), Origin::Environment);
        }
    }

    #[test]
    fn locates_the_local_ffmpeg_when_installed() {
        if let Some(ffmpeg) = crate::testing::ffmpeg() {
            assert!(major_version(ffmpeg.version()).is_none_or(|m| m >= MIN_MAJOR_VERSION));
            assert!(ffmpeg.has_encoder("flac").expect("encoders"));
            assert!(!ffmpeg.has_encoder("no_such_codec").expect("encoders"));
        }
    }
}
