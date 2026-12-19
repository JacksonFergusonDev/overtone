//! Overtone's use of the Apple framework helper (`overtone-apple`): which
//! features it asks about, where the helper and its capability cache live,
//! and the shape the desktop app shows. The generic plumbing is in
//! `overtone-apple-helper`. See `engineering/decisions/apple-on-device-ai.md`.
//!
//! The rule: show an Apple feature only when it's `Ready`. Settings mention
//! it only when it's `Setup` or `Failed`, which means the Mac should support
//! it; `Unsupported` features don't exist as far as the DJ can tell.

use std::path::{Path, PathBuf};

use overtone_apple_helper::{
    Capabilities, Capability, CapabilityState, FeatureSpec, HelperConfig, HelperProcess,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;

pub use overtone_apple_helper::HelperError;
pub use overtone_apple_helper::music;
pub use overtone_apple_helper::music::{AnalyzeOptions, MusicAnalysis};

/// Points at a specific helper binary, for development and tests.
pub const HELPER_ENV: &str = "OVERTONE_APPLE_HELPER";

const MUSIC_UNDERSTANDING: &str = music::FEATURE;
const FOUNDATION_MODELS: &str = "foundationModels";

const FEATURES: &[FeatureSpec] = &[
    FeatureSpec {
        name: MUSIC_UNDERSTANDING,
        min_macos: 27,
    },
    FeatureSpec {
        name: FOUNDATION_MODELS,
        min_macos: 26,
    },
];

/// The helper's file name.
const BINARY: &str = "overtone-apple";

/// The Cargo build folder that `exe` is in, such as `target` for
/// `target/debug/Overtone`.
fn build_folder(exe: &Path) -> Option<&Path> {
    exe.ancestors()
        .skip(1)
        .find(|dir| dir.file_name().is_some_and(|name| name == "target"))
}

/// Where to find `overtone-apple`: `OVERTONE_APPLE_HELPER`, then beside the
/// running executable (the app's sidecar), then, in debug builds, where
/// `just apple-helper` builds it.
fn config() -> HelperConfig {
    let mut dev_paths = Vec::new();
    if cfg!(debug_assertions) {
        // The build folder this runs from comes first. Worktrees share the
        // main checkout's, so Cargo may reuse this crate as another worktree
        // compiled it, whose path has no helper or no longer exists.
        let running = std::env::current_exe()
            .ok()
            .and_then(|exe| build_folder(&exe).map(Path::to_path_buf));
        let compiled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        for target in running.into_iter().chain([compiled]) {
            for profile in ["release", "debug"] {
                dev_paths.push(target.join("apple-helper").join(profile).join(BINARY));
            }
        }
    }
    HelperConfig {
        binary_name: BINARY,
        env_var: HELPER_ENV,
        dev_paths,
    }
}

/// The helper binary, if there is one.
pub fn helper_path() -> Option<PathBuf> {
    config().locate()
}

/// The default capability cache, beside the app's other caches
/// (`~/Library/Caches/com.jacksonferguson.overtone`).
pub fn default_cache_file() -> Option<PathBuf> {
    dirs_cache().map(|dir| dir.join("apple-capabilities.json"))
}

fn dirs_cache() -> Option<PathBuf> {
    overtone_fs::paths::app_cache_dir()
}

/// What each Apple feature can do here, probing the helper if the cache in
/// `cache_file` is stale. Takes a few seconds on a cache miss; run it off
/// the UI thread.
pub fn capabilities(cache_file: Option<&Path>) -> Capabilities {
    overtone_apple_helper::probe(&config(), FEATURES, cache_file)
}

/// One Apple feature's state for the desktop app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum AppleFeatureState {
    /// This Mac can't run it. The app hides it and says nothing.
    Unsupported,
    Ready,
    /// The Mac supports it but is waiting on the user or a download.
    Setup,
    /// The Mac supports it but it failed.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct AppleFeature {
    pub state: AppleFeatureState,
    /// What to tell the DJ for `setup` and `failed`.
    pub message: Option<String>,
}

/// Every Apple feature Overtone uses, for the desktop app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct AppleFeatures {
    /// Beats, keys, sections, and vocal activity (macOS 27 and later).
    pub music_understanding: AppleFeature,
    /// The on-device language model (macOS 26 and later).
    pub foundation_models: AppleFeature,
}

impl AppleFeatures {
    /// Every feature hidden, for before the probe has answered.
    pub fn unsupported() -> Self {
        let hidden = AppleFeature {
            state: AppleFeatureState::Unsupported,
            message: None,
        };
        Self {
            music_understanding: hidden.clone(),
            foundation_models: hidden,
        }
    }
}

impl From<&Capabilities> for AppleFeatures {
    fn from(caps: &Capabilities) -> Self {
        Self {
            music_understanding: feature(&caps.get(MUSIC_UNDERSTANDING)),
            foundation_models: feature(&caps.get(FOUNDATION_MODELS)),
        }
    }
}

fn feature(capability: &Capability) -> AppleFeature {
    let state = match capability.state {
        CapabilityState::Unsupported => AppleFeatureState::Unsupported,
        CapabilityState::Ready => AppleFeatureState::Ready,
        CapabilityState::Setup => AppleFeatureState::Setup,
        CapabilityState::Failed => AppleFeatureState::Failed,
    };
    AppleFeature {
        state,
        // Messages only matter where the app shows them.
        message: matches!(state, AppleFeatureState::Setup | AppleFeatureState::Failed)
            .then(|| capability.message.clone())
            .flatten(),
    }
}

/// A running helper for Music Understanding analysis. Keep one for a batch:
/// the first track in a process loads the models.
pub struct MusicAnalyzer {
    process: HelperProcess,
}

impl MusicAnalyzer {
    /// Starts the helper. Check [`capabilities`] first; this only fails when
    /// the helper is missing or won't start.
    pub fn start() -> Result<Self, CoreError> {
        let path = helper_path().ok_or(HelperError::NotFound)?;
        Ok(Self {
            process: HelperProcess::spawn(&path)?,
        })
    }

    pub fn analyze(
        &mut self,
        path: &Path,
        options: &AnalyzeOptions,
    ) -> Result<MusicAnalysis, CoreError> {
        Ok(music::analyze(&mut self.process, path, options)?)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn finds_the_build_folder_a_binary_runs_from() {
        for exe in [
            "/code/overtone/target/debug/Overtone",
            "/code/overtone/target/debug/deps/overtone_core-1234",
            "/code/overtone/target/aarch64-apple-darwin/debug/overtone-cli",
        ] {
            assert_eq!(
                build_folder(Path::new(exe)),
                Some(Path::new("/code/overtone/target")),
                "{exe}"
            );
        }
        let installed = "/Applications/Overtone.app/Contents/MacOS/Overtone";
        assert_eq!(build_folder(Path::new(installed)), None);
    }

    fn caps(music: CapabilityState, message: Option<&str>) -> Capabilities {
        let capability = |state| Capability {
            state,
            reason: None,
            message: message.map(str::to_owned),
            details: None,
        };
        Capabilities {
            features: BTreeMap::from([
                (MUSIC_UNDERSTANDING.to_owned(), capability(music)),
                (
                    FOUNDATION_MODELS.to_owned(),
                    capability(CapabilityState::Unsupported),
                ),
            ]),
            helper: None,
            os: None,
        }
    }

    #[test]
    fn messages_reach_the_app_only_for_setup_and_failed() {
        let failed = AppleFeatures::from(&caps(CapabilityState::Failed, Some("it broke")));
        assert_eq!(failed.music_understanding.state, AppleFeatureState::Failed);
        assert_eq!(
            failed.music_understanding.message.as_deref(),
            Some("it broke")
        );
        assert_eq!(failed.foundation_models.message, None);

        let ready = AppleFeatures::from(&caps(CapabilityState::Ready, Some("ignored")));
        assert_eq!(ready.music_understanding.state, AppleFeatureState::Ready);
        assert_eq!(ready.music_understanding.message, None);
    }

    #[test]
    fn a_missing_cache_file_still_probes() {
        let dir = tempfile::tempdir().unwrap();
        let caps = capabilities(Some(&dir.path().join("caps.json")));
        // Whatever this machine supports, both features get an answer.
        assert!(caps.features.contains_key(MUSIC_UNDERSTANDING));
        assert!(caps.features.contains_key(FOUNDATION_MODELS));
    }
}
