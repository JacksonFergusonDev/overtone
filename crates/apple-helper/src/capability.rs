//! Asking the helper what works on this Mac, with a cache so the probe (which
//! can load models for a few seconds) runs once per OS version and helper
//! build.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{HelperConfig, PROTOCOL_VERSION};

/// How long the whole `capabilities` probe may take. The helper gives each
/// feature 120 s of its own.
const PROBE_TIMEOUT: Duration = Duration::from_secs(150);

/// See the Swift `CapabilityState`. Hosts show a feature only when `Ready`,
/// and mention it in settings only when `Setup` or `Failed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CapabilityState {
    /// This Mac or OS can never run it. Hide it and say nothing.
    Unsupported,
    Ready,
    /// Supported, but waiting on something the user can fix or wait for.
    Setup,
    /// Supported, but trying it failed.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    pub state: CapabilityState,
    /// A stable reason for `Unsupported` and `Setup`, such as `osTooOld`,
    /// `platform`, `helperMissing`, or `modelNotReady`.
    #[serde(default)]
    pub reason: Option<String>,
    /// A plain-language explanation for settings.
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub details: Option<BTreeMap<String, String>>,
}

impl Capability {
    pub fn is_ready(&self) -> bool {
        self.state == CapabilityState::Ready
    }

    fn unsupported(reason: &str) -> Self {
        Self {
            state: CapabilityState::Unsupported,
            reason: Some(reason.to_owned()),
            message: None,
            details: None,
        }
    }

    fn failed(message: String) -> Self {
        Self {
            state: CapabilityState::Failed,
            reason: None,
            message: Some(message),
            details: None,
        }
    }
}

/// A feature the host wants to know about, and the oldest macOS major
/// version that has its framework. Below that version the feature is
/// `Unsupported` without asking the helper.
#[derive(Debug, Clone, Copy)]
pub struct FeatureSpec {
    /// The helper's name for it, such as `musicUnderstanding`.
    pub name: &'static str,
    pub min_macos: u32,
}

/// Every requested feature's capability, plus what was asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub features: BTreeMap<String, Capability>,
    /// The helper that answered, such as `overtone-apple 0.1.0`.
    pub helper: Option<String>,
    /// The macOS version, such as `27.2.1`.
    pub os: Option<String>,
}

impl Capabilities {
    /// The capability of `feature`; `Unsupported` if it wasn't requested.
    pub fn get(&self, feature: &str) -> Capability {
        self.features
            .get(feature)
            .cloned()
            .unwrap_or_else(|| Capability::unsupported("notRequested"))
    }

    pub fn is_ready(&self, feature: &str) -> bool {
        self.features.get(feature).is_some_and(Capability::is_ready)
    }

    fn all(features: &[FeatureSpec], capability: &Capability, os: Option<String>) -> Self {
        Self {
            features: features
                .iter()
                .map(|f| (f.name.to_owned(), capability.clone()))
                .collect(),
            helper: None,
            os,
        }
    }
}

/// The helper's `capabilities` answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    protocol: u32,
    helper: String,
    os: String,
    #[serde(default)]
    os_build: String,
    features: BTreeMap<String, Capability>,
}

/// What a cached report was made with. A different OS version or helper
/// binary probes again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CacheKey {
    os: String,
    helper: PathBuf,
    helper_len: u64,
    helper_modified: u64,
    protocol: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheFile {
    key: CacheKey,
    capabilities: Capabilities,
}

/// Works out what each feature can do here. Never fails: a missing helper,
/// an unsupported Mac, or a helper that crashes each become states.
///
/// `cache_file`, when given, holds the last answer. It's reused while the OS
/// version and helper binary are unchanged and every feature was `Ready` or
/// `Unsupported`; `Setup` and `Failed` can clear up, so they probe again.
pub fn probe(
    config: &HelperConfig,
    features: &[FeatureSpec],
    cache_file: Option<&Path>,
) -> Capabilities {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Capabilities::all(features, &Capability::unsupported("platform"), None);
    }
    let os = sysinfo::System::os_version().ok();
    let major = os.as_deref().and_then(major_version).unwrap_or(0);
    let Some(helper) = config.locate() else {
        return Capabilities::all(features, &Capability::unsupported("helperMissing"), os);
    };
    let too_old = |f: &FeatureSpec| major < f.min_macos;
    if features.iter().all(too_old) {
        return Capabilities::all(features, &Capability::unsupported("osTooOld"), os);
    }
    let key = cache_key(&helper, os.as_deref());
    if let (Some(file), Some(key)) = (cache_file, &key)
        && let Some(cached) = read_cache(file, key)
        && features
            .iter()
            .all(|f| cached.features.contains_key(f.name))
    {
        return cached;
    }
    let answer = match run_capabilities(&helper) {
        Ok(report) => from_report(report, features, os.clone()),
        Err(message) => Capabilities {
            features: features
                .iter()
                .map(|f| {
                    let capability = if too_old(f) {
                        Capability::unsupported("osTooOld")
                    } else {
                        Capability::failed(message.clone())
                    };
                    (f.name.to_owned(), capability)
                })
                .collect(),
            helper: None,
            os,
        },
    };
    if let (Some(file), Some(key)) = (cache_file, key)
        && answer.features.values().all(|c| {
            matches!(
                c.state,
                CapabilityState::Ready | CapabilityState::Unsupported
            )
        })
    {
        write_cache(file, key, &answer);
    }
    answer
}

fn from_report(report: Report, features: &[FeatureSpec], os: Option<String>) -> Capabilities {
    if report.protocol != PROTOCOL_VERSION {
        let message = format!(
            "The helper speaks protocol {}, but this build needs {PROTOCOL_VERSION}.",
            report.protocol
        );
        return Capabilities {
            features: features
                .iter()
                .map(|f| (f.name.to_owned(), Capability::failed(message.clone())))
                .collect(),
            helper: Some(report.helper),
            os,
        };
    }
    let mut known = report.features;
    Capabilities {
        features: features
            .iter()
            .map(|f| {
                let capability = known
                    .remove(f.name)
                    .unwrap_or_else(|| Capability::unsupported("unknownToHelper"));
                (f.name.to_owned(), capability)
            })
            .collect(),
        helper: Some(report.helper),
        os: Some(report.os).filter(|s| !s.is_empty()).or(os),
    }
}

fn run_capabilities(helper: &Path) -> Result<Report, String> {
    let mut child = Command::new(helper)
        .arg("capabilities")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Couldn't start the helper: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("The helper had no output.")?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        let result = stdout.read_to_string(&mut text).map(|_| text);
        let _ = sender.send(result);
    });
    let text = match receiver.recv_timeout(PROBE_TIMEOUT) {
        Ok(Ok(text)) => text,
        Ok(Err(e)) => return Err(format!("Couldn't read the helper's answer: {e}")),
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "The helper didn't answer within {} s.",
                PROBE_TIMEOUT.as_secs()
            ));
        }
    };
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("The helper stopped unexpectedly ({status})."));
    }
    serde_json::from_str(text.trim())
        .map_err(|e| format!("The helper's answer wasn't readable: {e}"))
}

fn major_version(os: &str) -> Option<u32> {
    os.split('.').next()?.trim().parse().ok()
}

fn cache_key(helper: &Path, os: Option<&str>) -> Option<CacheKey> {
    let meta = helper.metadata().ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(CacheKey {
        os: os?.to_owned(),
        helper: helper.to_path_buf(),
        helper_len: meta.len(),
        helper_modified: modified.as_secs(),
        protocol: PROTOCOL_VERSION,
    })
}

fn read_cache(file: &Path, key: &CacheKey) -> Option<Capabilities> {
    let text = std::fs::read_to_string(file).ok()?;
    let cached: CacheFile = serde_json::from_str(&text).ok()?;
    (cached.key == *key).then_some(cached.capabilities)
}

/// Best effort: a cache that can't be written only means probing again.
fn write_cache(file: &Path, key: CacheKey, capabilities: &Capabilities) {
    let Ok(text) = serde_json::to_string_pretty(&CacheFile {
        key,
        capabilities: capabilities.clone(),
    }) else {
        return;
    };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temp = file.with_extension("json.tmp");
    if std::fs::write(&temp, text).is_ok() {
        let _ = std::fs::rename(&temp, file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEATURES: &[FeatureSpec] = &[
        FeatureSpec {
            name: "musicUnderstanding",
            min_macos: 27,
        },
        FeatureSpec {
            name: "foundationModels",
            min_macos: 26,
        },
    ];

    fn report(protocol: u32) -> Report {
        serde_json::from_str(&format!(
            r#"{{"protocol":{protocol},"helper":"h 1","os":"27.2.1","osBuild":"26B131",
            "features":{{"musicUnderstanding":{{"state":"ready"}},
            "foundationModels":{{"state":"setup","reason":"modelNotReady","message":"downloading"}},
            "extra":{{"state":"ready"}}}}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn maps_the_helpers_report_to_requested_features() {
        let caps = from_report(report(PROTOCOL_VERSION), FEATURES, None);
        assert!(caps.is_ready("musicUnderstanding"));
        let fm = caps.get("foundationModels");
        assert_eq!(fm.state, CapabilityState::Setup);
        assert_eq!(fm.reason.as_deref(), Some("modelNotReady"));
        assert!(!caps.features.contains_key("extra"));
        assert_eq!(caps.get("other").state, CapabilityState::Unsupported);
        assert_eq!(caps.os.as_deref(), Some("27.2.1"));
    }

    #[test]
    fn another_protocol_version_fails_every_feature() {
        let caps = from_report(report(PROTOCOL_VERSION + 1), FEATURES, None);
        assert!(
            caps.features
                .values()
                .all(|c| c.state == CapabilityState::Failed)
        );
    }

    #[test]
    fn a_missing_helper_is_unsupported_not_failed() {
        let config = HelperConfig {
            binary_name: "definitely-not-a-helper",
            env_var: "APPLE_HELPER_TEST_MISSING",
            dev_paths: vec![],
        };
        let caps = probe(&config, FEATURES, None);
        assert!(
            caps.features
                .values()
                .all(|c| c.state == CapabilityState::Unsupported)
        );
    }

    #[test]
    fn parses_macos_major_versions() {
        assert_eq!(major_version("27.2.1"), Some(27));
        assert_eq!(major_version("26"), Some(26));
        assert_eq!(major_version("Sonoma"), None);
    }

    #[cfg(unix)]
    fn fake_helper(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fake-helper");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn runs_the_helper_and_reads_its_report() {
        let dir = tempfile::tempdir().unwrap();
        let helper = fake_helper(
            dir.path(),
            r#"echo '{"protocol":1,"helper":"fake 1","os":"27.0","features":{"musicUnderstanding":{"state":"ready"}}}'"#,
        );
        let report = run_capabilities(&helper).unwrap();
        assert_eq!(report.helper, "fake 1");
        assert!(report.features["musicUnderstanding"].is_ready());

        let crashing = fake_helper(dir.path(), "exit 3");
        assert!(run_capabilities(&crashing).unwrap_err().contains("stopped"));
    }

    #[test]
    fn cache_is_reused_only_for_the_same_key() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("caps.json");
        let key = CacheKey {
            os: "27.2.1".into(),
            helper: "/h".into(),
            helper_len: 10,
            helper_modified: 20,
            protocol: PROTOCOL_VERSION,
        };
        let caps = from_report(report(PROTOCOL_VERSION), FEATURES, None);
        write_cache(&file, key.clone(), &caps);
        assert_eq!(read_cache(&file, &key), Some(caps));
        let updated = CacheKey {
            os: "27.3".into(),
            ..key
        };
        assert_eq!(read_cache(&file, &updated), None);
    }
}
