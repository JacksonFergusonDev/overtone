//! In-app Android APK update check and SHA-256-verified downloader against
//! immutable `android-<versionCode>` GitHub prereleases.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::State;
use tauri::ipc::Channel;
use ts_rs::TS;

use super::join_error;
use crate::error::CommandError;
use crate::state::AppState;

const RELEASES_API_URL: &str =
    "https://api.github.com/repos/JacksonFergusonDev/overtone/releases?per_page=10";
const RELEASE_DOWNLOAD_PREFIX: &str =
    "https://github.com/JacksonFergusonDev/overtone/releases/download/";
const ANDROID_TAG_PREFIX: &str = "android-";
const MANIFEST_FILENAME: &str = "latest.json";
const APK_FILENAME: &str = "overtone-aarch64.apk";
const USER_AGENT: &str = concat!("overtone/", env!("CARGO_PKG_VERSION"));
/// How long the APK download may go without receiving any bytes before it
/// gives up. There is no total limit, so slow connections still finish.
const DOWNLOAD_STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Metadata published alongside the APK in each `android-<versionCode>` prerelease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AndroidUpdateManifest {
    pub version_code: u32,
    pub commit_sha: String,
    pub built_at: String,
    pub apk_url: String,
    pub apk_sha256: String,
    pub apk_size: u64,
}

/// Comparison between the running Android build and the latest published build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AndroidUpdateStatus {
    pub current_version_code: u32,
    pub current_commit_sha: Option<String>,
    pub latest: AndroidUpdateManifest,
    pub update_available: bool,
}

/// Download progress emitted while fetching the APK.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AndroidUpdateProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
}

/// A downloaded, SHA-256-verified APK and the manifest it was checked against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AndroidUpdateDownload {
    pub path: String,
    pub manifest: AndroidUpdateManifest,
}

fn current_version_code() -> u32 {
    // Set by build.rs from the same sources Gradle uses for the APK's versionCode.
    env!("OVERTONE_RESOLVED_ANDROID_VERSION_CODE")
        .parse::<u32>()
        .unwrap_or(1)
}

fn current_commit_sha() -> Option<String> {
    option_env!("OVERTONE_GIT_SHA")
        .map(str::trim)
        .filter(|sha| !sha.is_empty())
        .map(ToOwned::to_owned)
}

fn is_update_available(
    current_code: u32,
    current_sha: Option<&str>,
    latest: &AndroidUpdateManifest,
) -> bool {
    if latest.version_code > current_code {
        return true;
    }
    if latest.version_code == current_code
        && let Some(sha) = current_sha
        && !latest.commit_sha.is_empty()
        && sha != latest.commit_sha
    {
        return true;
    }
    false
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    #[serde(default)]
    assets: Vec<GitHubReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseAsset {
    name: String,
    browser_download_url: String,
}

fn parse_android_release_tag(tag: &str) -> Option<u32> {
    let digits = tag.strip_prefix(ANDROID_TAG_PREFIX)?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok()
}

fn latest_manifest_url_from_releases(releases: &[GitHubRelease]) -> Option<&str> {
    releases
        .iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let version_code = parse_android_release_tag(&release.tag_name)?;
            let expected_prefix = format!("{RELEASE_DOWNLOAD_PREFIX}{}/", release.tag_name);
            let url = release.assets.iter().find_map(|asset| {
                (asset.name == MANIFEST_FILENAME
                    && asset.browser_download_url.starts_with(&expected_prefix))
                .then_some(asset.browser_download_url.as_str())
            })?;
            Some((version_code, url))
        })
        .max_by_key(|(version_code, _)| *version_code)
        .map(|(_, url)| url)
}

fn validate_manifest(manifest: &AndroidUpdateManifest) -> Result<(), CommandError> {
    let valid_url = manifest
        .apk_url
        .strip_prefix(RELEASE_DOWNLOAD_PREFIX)
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(tag, apk_name)| {
            parse_android_release_tag(tag).is_some()
                && !apk_name.contains('/')
                && Path::new(apk_name)
                    .extension()
                    .is_some_and(|ext| ext == "apk")
                && apk_name.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte == b'.'
                })
                && !apk_name.contains("..")
        });
    if !valid_url {
        return Err(CommandError::io(
            "update manifest APK URL does not point to an Overtone android-* release",
        ));
    }
    if manifest.apk_sha256.len() != 64
        || !manifest
            .apk_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(CommandError::io("update manifest has an invalid SHA-256"));
    }
    Ok(())
}

/// Agent for the small manifest request, bounded end to end.
fn manifest_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Agent for the APK download. It fails when the connection stalls rather
/// than after a fixed total time, so a slow mobile link can still finish.
fn download_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_per_read(Some(DOWNLOAD_STALL_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into()
}

fn fetch_manifest() -> Result<AndroidUpdateManifest, CommandError> {
    let agent = manifest_agent();
    let mut releases_response = agent
        .get(RELEASES_API_URL)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|err| CommandError::io(format!("couldn't check for updates: {err}")))?;
    let releases_status = releases_response.status().as_u16();
    let releases_body = releases_response
        .body_mut()
        .read_to_string()
        .map_err(|err| CommandError::io(format!("couldn't read releases list: {err}")))?;
    if releases_status == 403 || releases_status == 429 {
        return Err(CommandError::io(
            "GitHub API rate limit reached while checking for updates; try again in a few minutes",
        ));
    }
    if releases_status != 200 {
        return Err(CommandError::io(format!(
            "update check failed with HTTP {releases_status}"
        )));
    }
    let releases: Vec<GitHubRelease> = serde_json::from_str(&releases_body)
        .map_err(|err| CommandError::io(format!("invalid releases response: {err}")))?;
    let manifest_url = latest_manifest_url_from_releases(&releases).ok_or_else(|| {
        CommandError::io(
            "no Android update release is available right now; if a build was just published, try again in a minute",
        )
    })?;

    let mut response = agent
        .get(manifest_url)
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|err| CommandError::io(format!("couldn't fetch update manifest: {err}")))?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|err| CommandError::io(format!("couldn't read update manifest: {err}")))?;
    if status == 404 {
        return Err(CommandError::io(
            "no update manifest is available right now; if a build was just published, try again in a minute",
        ));
    }
    if status != 200 {
        return Err(CommandError::io(format!(
            "update check failed with HTTP {status}"
        )));
    }
    let manifest: AndroidUpdateManifest = serde_json::from_str(&body)
        .map_err(|err| CommandError::io(format!("invalid update manifest: {err}")))?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

fn hex_digest(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn download_verified_apk(
    updates_dir: &Path,
    manifest: &AndroidUpdateManifest,
    on_progress: impl Fn(AndroidUpdateProgress),
) -> Result<PathBuf, CommandError> {
    validate_manifest(manifest)?;
    std::fs::create_dir_all(updates_dir)
        .map_err(|err| CommandError::io(format!("couldn't create updates folder: {err}")))?;

    let final_path = updates_dir.join(APK_FILENAME);
    let tmp_path = updates_dir.join(format!("{APK_FILENAME}.tmp"));

    let agent = download_agent();
    let mut response = agent
        .get(&manifest.apk_url)
        .call()
        .map_err(|err| CommandError::io(format!("couldn't download APK: {err}")))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(CommandError::io(format!(
            "APK download failed with HTTP {status}"
        )));
    }

    let total_bytes = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(manifest.apk_size);

    let mut reader = response.body_mut().as_reader();
    let mut file = std::fs::File::create(&tmp_path)
        .map_err(|err| CommandError::io(format!("couldn't create temp APK: {err}")))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut last_reported = 0u64;

    loop {
        let read = reader.read(&mut buf).map_err(|err| {
            let _ = std::fs::remove_file(&tmp_path);
            CommandError::io(format!("download interrupted: {err}"))
        })?;
        if read == 0 {
            break;
        }
        file.write_all(&buf[..read]).map_err(|err| {
            let _ = std::fs::remove_file(&tmp_path);
            CommandError::io(format!("couldn't write APK: {err}"))
        })?;
        hasher.update(&buf[..read]);
        downloaded = downloaded.saturating_add(read as u64);
        if downloaded.saturating_sub(last_reported) >= 256 * 1024 {
            last_reported = downloaded;
            on_progress(AndroidUpdateProgress {
                downloaded_bytes: downloaded,
                total_bytes,
            });
        }
    }
    file.flush()
        .map_err(|err| CommandError::io(format!("couldn't flush APK: {err}")))?;
    drop(file);

    on_progress(AndroidUpdateProgress {
        downloaded_bytes: downloaded,
        total_bytes,
    });

    let actual_sha = hex_digest(&hasher.finalize());
    if !actual_sha.eq_ignore_ascii_case(&manifest.apk_sha256) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CommandError::io(
            "downloaded APK failed SHA-256 verification; please retry",
        ));
    }

    std::fs::rename(&tmp_path, &final_path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp_path);
        CommandError::io(format!("couldn't finalize downloaded APK: {err}"))
    })?;

    Ok(final_path)
}

#[tauri::command]
pub async fn android_update_check() -> Result<AndroidUpdateStatus, CommandError> {
    tauri::async_runtime::spawn_blocking(|| {
        let latest = fetch_manifest()?;
        let current_version_code = current_version_code();
        let current_commit_sha = current_commit_sha();
        let update_available =
            is_update_available(current_version_code, current_commit_sha.as_deref(), &latest);
        Ok(AndroidUpdateStatus {
            current_version_code,
            current_commit_sha,
            latest,
            update_available,
        })
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn android_update_download(
    state: State<'_, AppState>,
    on_progress: Channel<AndroidUpdateProgress>,
) -> Result<AndroidUpdateDownload, CommandError> {
    let updates_dir = state.updates_dir().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let manifest = fetch_manifest()?;
        let path = download_verified_apk(&updates_dir, &manifest, |progress| {
            let _ = on_progress.send(progress);
        })?;
        Ok(AndroidUpdateDownload {
            path: path.to_string_lossy().into_owned(),
            manifest,
        })
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest(version_code: u32, sha: &str) -> AndroidUpdateManifest {
        AndroidUpdateManifest {
            version_code,
            commit_sha: sha.to_string(),
            built_at: "2026-12-16T18:00:00Z".to_string(),
            apk_url: format!(
                "{RELEASE_DOWNLOAD_PREFIX}android-{version_code}/overtone-aarch64-{version_code}.apk"
            ),
            apk_sha256: "a".repeat(64),
            apk_size: 12_345_678,
        }
    }

    #[test]
    fn compares_version_codes_and_commit_shas() {
        let newer = sample_manifest(10042, "bbbb");
        assert!(is_update_available(10041, Some("aaaa"), &newer));
        assert!(!is_update_available(10042, Some("bbbb"), &newer));
        assert!(is_update_available(10042, Some("aaaa"), &newer));
        assert!(!is_update_available(10043, Some("cccc"), &newer));
    }

    #[test]
    fn rejects_unexpected_apk_url_or_bad_sha() {
        let mut bad_url = sample_manifest(10042, "bbbb");
        bad_url.apk_url = "https://evil.example/overtone.apk".to_string();
        assert!(validate_manifest(&bad_url).is_err());

        let mut legacy_rolling = sample_manifest(10042, "bbbb");
        legacy_rolling.apk_url = format!("{RELEASE_DOWNLOAD_PREFIX}android-latest/{APK_FILENAME}");
        assert!(validate_manifest(&legacy_rolling).is_err());

        let mut traversal = sample_manifest(10042, "bbbb");
        traversal.apk_url = format!("{RELEASE_DOWNLOAD_PREFIX}android-10042/../v1.0.0/other.apk");
        assert!(validate_manifest(&traversal).is_err());

        let versioned = sample_manifest(10042, "bbbb");
        assert!(validate_manifest(&versioned).is_ok());

        let mut bad_sha = sample_manifest(10042, "bbbb");
        bad_sha.apk_sha256 = "not-a-sha".to_string();
        assert!(validate_manifest(&bad_sha).is_err());
    }

    #[test]
    fn selects_highest_android_prerelease_manifest_url() {
        let releases = vec![
            GitHubRelease {
                tag_name: "v0.1.0".to_string(),
                draft: false,
                assets: vec![GitHubReleaseAsset {
                    name: MANIFEST_FILENAME.to_string(),
                    browser_download_url: format!("{RELEASE_DOWNLOAD_PREFIX}v0.1.0/latest.json"),
                }],
            },
            GitHubRelease {
                tag_name: "android-10199".to_string(),
                draft: true,
                assets: vec![GitHubReleaseAsset {
                    name: MANIFEST_FILENAME.to_string(),
                    browser_download_url: format!(
                        "{RELEASE_DOWNLOAD_PREFIX}android-10199/latest.json"
                    ),
                }],
            },
            GitHubRelease {
                tag_name: "android-10182".to_string(),
                draft: false,
                assets: vec![GitHubReleaseAsset {
                    name: MANIFEST_FILENAME.to_string(),
                    browser_download_url: format!(
                        "{RELEASE_DOWNLOAD_PREFIX}android-10182/latest.json"
                    ),
                }],
            },
            GitHubRelease {
                tag_name: "android-10192".to_string(),
                draft: false,
                assets: vec![GitHubReleaseAsset {
                    name: MANIFEST_FILENAME.to_string(),
                    browser_download_url: format!(
                        "{RELEASE_DOWNLOAD_PREFIX}android-10192/latest.json"
                    ),
                }],
            },
            GitHubRelease {
                tag_name: "android-10200".to_string(),
                draft: false,
                assets: vec![GitHubReleaseAsset {
                    name: MANIFEST_FILENAME.to_string(),
                    browser_download_url: "https://evil.example/latest.json".to_string(),
                }],
            },
        ];

        assert_eq!(
            latest_manifest_url_from_releases(&releases),
            Some(
                "https://github.com/JacksonFergusonDev/overtone/releases/download/android-10192/latest.json"
            )
        );
    }
}
