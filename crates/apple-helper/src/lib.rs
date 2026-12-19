//! Runs the Apple framework helper, a small Swift program that reaches
//! Swift-only system frameworks (Music Understanding, Foundation Models), as
//! a child process speaking JSON lines.
//!
//! A child process rather than linked Swift: the workspace forbids `unsafe`,
//! a framework crash only kills the helper, and the Rust build needs no
//! Swift toolchain. See `engineering/decisions/apple-on-device-ai.md`.
//!
//! Nothing here is specific to Overtone. The host passes a [`HelperConfig`]
//! (binary name, environment variable, development paths) and the features
//! it cares about, so this crate and the Swift package's library modules can
//! move to a shared repository unchanged.
//!
//! The rule for hosts: show a feature only when its [`Capability`] is
//! [`CapabilityState::Ready`]. [`probe`] never fails; every problem becomes
//! a state, and only `Setup` and `Failed` are worth telling the user about.

mod capability;
pub mod music;
mod process;

use std::path::{Path, PathBuf};

use thiserror::Error;

pub use capability::{Capabilities, Capability, CapabilityState, FeatureSpec, probe};
pub use process::HelperProcess;

/// The wire protocol version this crate speaks. A helper reporting another
/// version is treated as failed.
pub const PROTOCOL_VERSION: u32 = 1;

/// How a host finds its helper.
#[derive(Debug, Clone)]
pub struct HelperConfig {
    /// The helper's file name, such as `overtone-apple`.
    pub binary_name: &'static str,
    /// An environment variable that points at a specific helper binary.
    pub env_var: &'static str,
    /// Where development builds put the helper, checked after the
    /// environment variable and the copy bundled beside the executable.
    pub dev_paths: Vec<PathBuf>,
}

impl HelperConfig {
    /// Finds the helper: the environment variable, then beside the running
    /// executable (a bundled sidecar), then `dev_paths`.
    pub fn locate(&self) -> Option<PathBuf> {
        if let Some(path) = std::env::var_os(self.env_var).filter(|v| !v.is_empty()) {
            let path = PathBuf::from(path);
            return is_executable(&path).then_some(path);
        }
        let bundled = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join(self.binary_name)));
        bundled
            .into_iter()
            .chain(self.dev_paths.iter().cloned())
            .find(|candidate| is_executable(candidate))
    }
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[derive(Debug, Error)]
pub enum HelperError {
    #[error("the Apple framework helper wasn't found")]
    NotFound,
    #[error("couldn't start the Apple framework helper at {path}: {source}")]
    Spawn {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("the Apple framework helper stopped unexpectedly")]
    Exited,
    #[error("the Apple framework helper didn't answer within {0} s")]
    TimedOut(u64),
    #[error("the Apple framework helper sent something unexpected: {0}")]
    Protocol(String),
    /// The helper ran the command and reported an error.
    #[error("{message}")]
    Command { code: String, message: String },
    #[error("I/O error talking to the Apple framework helper: {0}")]
    Io(#[from] std::io::Error),
}

impl HelperError {
    /// The helper's error code for [`HelperError::Command`], such as
    /// `notFound`, `invalidAsset`, or `unavailable`.
    pub fn command_code(&self) -> Option<&str> {
        match self {
            Self::Command { code, .. } => Some(code),
            _ => None,
        }
    }
}

/// Writes an executable shell script to `path` from another process.
///
/// On Linux, a file can't be run while any process has it open for writing.
/// If this process wrote it, a helper that another test starts at the same
/// moment could inherit the open file and make running it fail with "Text
/// file busy".
#[cfg(all(test, unix))]
pub(crate) fn write_script(path: &Path, body: &str) {
    let status = std::process::Command::new("/bin/sh")
        .args(["-c", r#"printf '%s' "$2" > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .arg(format!("#!/bin/sh\n{body}\n"))
        .status()
        .unwrap();
    assert!(status.success(), "couldn't write {}", path.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_prefers_the_environment_variable() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("helper");
        std::fs::write(&fake, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let config = HelperConfig {
            binary_name: "no-such-helper",
            env_var: "APPLE_HELPER_TEST_LOCATE_ENV",
            dev_paths: vec![fake.clone()],
        };
        // Without the variable, the dev path is found.
        assert_eq!(config.locate(), Some(fake.clone()));
        let missing = HelperConfig {
            dev_paths: vec![dir.path().join("absent")],
            ..config
        };
        assert_eq!(missing.locate(), None);
    }
}
