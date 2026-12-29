//! `ureq`-based HTTP client for the mobile companion, plus high-level sync,
//! audio cache download, and LRU eviction helpers.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::Duration;

use overtone_library::{
    CompanionAudioQuality, CompanionHost, CompanionOutboxEntry, Library, SteadyTime,
    on_todays_clock,
};
use overtone_model::TrackId;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::catalog::{SyncImportStats, drop_cached_audio, import_catalog};
use crate::protocol::{
    CATALOG_FORMATS, CatalogResponse, CompanionOp, CompanionOpEnvelope, HealthResponse,
    IdentityResponse, MusicMapResponse, OpsBatchRequest, OpsBatchResponse, PairRequest,
    PairResponse,
};
use crate::token::now_millis;
use crate::{CompanionError, is_plain_host_id};

/// Time allowed to reach the desktop, so an offline Mac fails quickly.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Longest silence accepted while waiting for data. There is no limit on a
/// whole transfer: a long WAV over a slow link takes as long as it takes.
const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// Longest silence accepted for audio, where the desktop may first have to
/// transcode hours of music before sending its first byte.
const AUDIO_READ_TIMEOUT: Duration = Duration::from_mins(5);

/// Largest JSON response accepted. A catalog takes about 1.2 KB per track, so
/// this leaves room for several hundred thousand tracks.
const MAX_JSON_BYTES: u64 = 512 * 1024 * 1024;

/// How long an edit the host turned down stays in the list (30 days).
const REJECTED_OP_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Start of the extension of a download that hasn't finished.
const PARTIAL_PREFIX: &str = "part-";

/// A partial download untouched for this long was left by an app that was
/// killed, not one still running (a day).
const ABANDONED_AFTER: Duration = Duration::from_hours(24);

/// Ops sent per request, well under the server's 2 MB request limit.
const OPS_PER_REQUEST: usize = 500;

fn agent(read_timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(read_timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Result of a full two-way companion sync cycle (push outbox + pull catalog).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SyncSummary {
    pub host_id: String,
    pub ops_pushed: usize,
    pub ops_skipped: usize,
    pub import: SyncImportStats,
}

/// HTTP client for talking to a paired desktop Overtone companion server.
#[derive(Debug, Clone)]
pub struct CompanionClient {
    base_url: String,
    token: String,
    agent: ureq::Agent,
    audio_agent: ureq::Agent,
}

impl CompanionClient {
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        Self {
            base_url,
            token: token.into(),
            agent: agent(READ_TIMEOUT),
            audio_agent: agent(AUDIO_READ_TIMEOUT),
        }
    }

    /// Exchanges a desktop 6-digit pairing code for a long-lived device token.
    pub fn pair(
        base_url: &str,
        code: &str,
        device_name: &str,
    ) -> Result<PairResponse, CompanionError> {
        Self::pair_with(
            base_url,
            &PairRequest {
                code: code.trim().to_string(),
                device_name: device_name.to_string(),
                host_id: None,
                previous_token: None,
            },
        )
    }

    /// Tries each of a desktop's addresses in turn and returns the first that
    /// pairs.
    ///
    /// With a `host_id`, each address is first asked which host it is. Away
    /// from home, the desktop's Wi-Fi address can belong to any device, and only
    /// the desktop meant gets the code and the phone's earlier token. Its answer
    /// is final: another address is the same desktop, where a wrong code would
    /// only use up one more guess.
    pub fn pair_at_any(
        base_urls: &[String],
        request: &PairRequest,
    ) -> Result<(String, PairResponse), CompanionError> {
        let mut failure = None;
        for base_url in base_urls {
            let error = match &request.host_id {
                Some(expected) => match Self::host_id_at(base_url) {
                    Ok(found) if found == *expected => {
                        let response = Self::pair_with(base_url, request)?;
                        return Ok((base_url.clone(), response));
                    }
                    Ok(_) => CompanionError::OtherDesktop(base_url.clone()),
                    Err(error) => error,
                },
                None => match Self::pair_with(base_url, request) {
                    Ok(response) => return Ok((base_url.clone(), response)),
                    Err(error) => error,
                },
            };
            // Another Overtone says more than an address without one.
            if failure.is_none() || matches!(error, CompanionError::OtherDesktop(_)) {
                failure = Some(error);
            }
        }
        Err(failure.unwrap_or_else(|| CompanionError::Http("no address to pair with".to_string())))
    }

    /// The ID of the host at `base_url`. Sends nothing but the request, so it
    /// is safe to ask an address that may belong to another host.
    pub fn host_id_at(base_url: &str) -> Result<String, CompanionError> {
        let url = format!("{}/v1/identity", base_url.trim_end_matches('/'));
        let mut resp = agent(CONNECT_TIMEOUT)
            .get(&url)
            .call()
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        parse_json_response::<IdentityResponse>(&mut resp)
            .map(|identity| identity.host_id)
            .map_err(|_| CompanionError::Http(format!("no Overtone host at {base_url}")))
    }

    /// Sends one pairing request to `base_url`.
    pub fn pair_with(
        base_url: &str,
        request: &PairRequest,
    ) -> Result<PairResponse, CompanionError> {
        let url = format!("{}/v1/pair", base_url.trim_end_matches('/'));
        let mut resp = agent(READ_TIMEOUT)
            .post(&url)
            .send_json(request)
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        if status == 401 {
            return Err(CompanionError::InvalidPairingCode);
        }
        if status != 200 {
            return Err(CompanionError::HttpStatus { status, body });
        }
        let answer: PairResponse = serde_json::from_str(&body)?;
        if !is_plain_host_id(&answer.host_id) {
            return Err(CompanionError::BadHostId);
        }
        Ok(answer)
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.token)
    }

    pub fn health(&self) -> Result<HealthResponse, CompanionError> {
        let url = format!("{}/v1/health", self.base_url);
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header())
            .call()
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        parse_json_response(&mut resp)
    }

    /// Fetches the catalog. `epoch` is the catalog epoch `since_rev` belongs
    /// to, for a client that has one: the host takes a different epoch to mean
    /// the revision is no use, and a higher revision than its own in its
    /// current epoch to mean its database went back.
    pub fn fetch_catalog(
        &self,
        since_rev: u64,
        epoch: Option<&str>,
    ) -> Result<CatalogResponse, CompanionError> {
        let mut url = format!(
            "{}/v1/catalog?since_rev={since_rev}&formats={CATALOG_FORMATS}",
            self.base_url
        );
        // Hosts name epochs with hex digits. Anything else is not sent, rather
        // than put into the address as it is.
        if let Some(epoch) = epoch.filter(|e| is_plain_epoch(e)) {
            url.push_str("&epoch=");
            url.push_str(epoch);
        }
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header())
            .call()
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        parse_json_response(&mut resp)
    }

    /// The desktop's map for a track, or `None` if it has none.
    pub fn fetch_music_map(
        &self,
        remote_track_id: i64,
    ) -> Result<Option<MusicMapResponse>, CompanionError> {
        let url = format!("{}/v1/tracks/{remote_track_id}/music-map", self.base_url);
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header())
            .call()
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        if resp.status().as_u16() == 204 {
            return Ok(None);
        }
        parse_json_response(&mut resp).map(Some)
    }

    pub fn fetch_waveform(&self, remote_track_id: i64) -> Result<Option<Vec<u8>>, CompanionError> {
        let url = format!("{}/v1/tracks/{remote_track_id}/waveform", self.base_url);
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header())
            .call()
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        let status = resp.status().as_u16();
        if status == 204 {
            return Ok(None);
        }
        if status == 401 {
            return Err(CompanionError::Unauthorized);
        }
        if status != 200 {
            let body = resp.body_mut().read_to_string().unwrap_or_default();
            return Err(CompanionError::HttpStatus { status, body });
        }
        let mut bytes = Vec::new();
        resp.body_mut()
            .as_reader()
            .read_to_end(&mut bytes)
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        Ok(Some(bytes))
    }

    /// Downloads audio for `remote_track_id` at `quality` into `dest_path`
    /// atomically (temp file + rename) and returns the number of bytes written.
    pub fn download_audio(
        &self,
        remote_track_id: i64,
        quality: CompanionAudioQuality,
        dest_path: &Path,
    ) -> Result<u64, CompanionError> {
        let url = format!(
            "{}/v1/tracks/{remote_track_id}/audio?quality={}",
            self.base_url,
            quality.as_str()
        );
        let mut resp = self
            .audio_agent
            .get(&url)
            .header("Authorization", &self.auth_header())
            .call()
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        let status = resp.status().as_u16();
        if status == 401 {
            return Err(CompanionError::Unauthorized);
        }
        if status == 404 {
            return Err(CompanionError::TrackNotFound(remote_track_id));
        }
        if status != 200 {
            let body = resp.body_mut().read_to_string().unwrap_or_default();
            return Err(CompanionError::HttpStatus { status, body });
        }

        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| CompanionError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let tmp_path =
            dest_path.with_extension(format!("{PARTIAL_PREFIX}{}", uuid::Uuid::new_v4().simple()));
        let mut file = std::fs::File::create(&tmp_path).map_err(|source| CompanionError::Io {
            path: tmp_path.clone(),
            source,
        })?;
        let written = std::io::copy(&mut resp.body_mut().as_reader(), &mut file).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_path);
            CompanionError::Http(e.to_string())
        })?;
        drop(file);

        std::fs::rename(&tmp_path, dest_path).map_err(|source| {
            let _ = std::fs::remove_file(&tmp_path);
            CompanionError::Io {
                path: dest_path.to_path_buf(),
                source,
            }
        })?;

        Ok(written)
    }

    /// Downloads the original audio of `remote_track_id` into the file at `dest`,
    /// writing to that exact path (no temporary file, no rename), and picks up
    /// where an earlier attempt stopped if a partial file is there: the server
    /// is asked for the rest with a `Range` header. Returns the file's final
    /// size. The caller owns `dest`: it is only replaced when it can't be
    /// continued, and the bytes are not checked, so verify them before using
    /// the file.
    ///
    /// The server names each version of a file (`ETag`), and the name is kept
    /// beside `dest` while it is incomplete. The rest is only added if it is of
    /// the same version. A partial file without that name is started again.
    pub fn download_original_resumable(
        &self,
        remote_track_id: i64,
        dest: &Path,
    ) -> Result<u64, CompanionError> {
        let url = format!(
            "{}/v1/tracks/{remote_track_id}/audio?quality=original",
            self.base_url
        );
        let io = |source| CompanionError::Io {
            path: dest.to_path_buf(),
            source,
        };
        let tag_path = version_tag_path(dest);
        let mut retried_after_416 = false;
        loop {
            let tag = std::fs::read_to_string(&tag_path).ok();
            let have = std::fs::metadata(dest).map_or(0, |m| m.len());
            let mut request = self
                .audio_agent
                .get(&url)
                .header("Authorization", &self.auth_header());
            if let Some(tag) = tag.filter(|_| have > 0) {
                request = request
                    .header("Range", &format!("bytes={have}-"))
                    .header("If-Range", &tag);
            }
            let mut resp = request
                .call()
                .map_err(|e| CompanionError::Http(e.to_string()))?;
            match resp.status().as_u16() {
                401 => return Err(CompanionError::Unauthorized),
                404 => return Err(CompanionError::TrackNotFound(remote_track_id)),
                // What is on disk is already everything, or does not match the
                // server's file: clear partial state and retry once from scratch.
                416 if !retried_after_416 => {
                    retried_after_416 = true;
                    remove_if_there(&tag_path).map_err(io)?;
                    remove_if_there(dest).map_err(io)?;
                    continue;
                }
                200 | 206 => {}
                status => {
                    let body = resp.body_mut().read_to_string().unwrap_or_default();
                    return Err(CompanionError::HttpStatus { status, body });
                }
            }
            let resumed = resp.status().as_u16() == 206;
            if !resumed {
                // In this order, so that stopping at any point leaves either no
                // name or the name of the version that is in the file.
                remove_if_there(&tag_path).map_err(io)?;
                remove_if_there(dest).map_err(io)?;
                let tag = resp.headers().get("ETag").and_then(|v| v.to_str().ok());
                // A weak name does not promise the same bytes.
                if let Some(tag) = tag.filter(|tag| tag.starts_with('"')) {
                    std::fs::write(&tag_path, tag).map_err(io)?;
                }
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(resumed)
                .truncate(!resumed)
                .open(dest)
                .map_err(io)?;
            std::io::copy(&mut resp.body_mut().as_reader(), &mut file)
                .map_err(|e| CompanionError::Http(e.to_string()))?;
            remove_if_there(&tag_path).map_err(io)?;
            return Ok(file.metadata().map_err(io)?.len());
        }
    }

    /// Sends queued edits. `seen` is the catalog epoch this device last synced
    /// with and the revision stored with it, if it has both (see
    /// [`OpsBatchRequest::catalog_epoch`]).
    pub fn push_ops(
        &self,
        ops: &[CompanionOpEnvelope],
        seen: Option<(&str, u64)>,
    ) -> Result<OpsBatchResponse, CompanionError> {
        let url = format!("{}/v1/ops", self.base_url);
        let req = OpsBatchRequest {
            sent_at: now_millis(),
            ops: ops.to_vec(),
            catalog_epoch: seen.map(|(epoch, _)| epoch.to_owned()),
            last_rev: seen.map(|(_, rev)| rev),
        };
        let mut resp = self
            .agent
            .post(&url)
            .header("Authorization", &self.auth_header())
            .send_json(&req)
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        parse_json_response(&mut resp)
    }
}

/// Where the server's name for the version in a partial file is kept.
fn version_tag_path(partial: &Path) -> PathBuf {
    let mut name = partial.as_os_str().to_owned();
    name.push(".etag");
    PathBuf::from(name)
}

fn remove_if_there(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn is_plain_epoch(epoch: &str) -> bool {
    !epoch.is_empty()
        && epoch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn parse_json_response<T: serde::de::DeserializeOwned>(
    resp: &mut ureq::http::Response<ureq::Body>,
) -> Result<T, CompanionError> {
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .with_config()
        .limit(MAX_JSON_BYTES)
        .read_to_string()
        .map_err(|e| CompanionError::Http(e.to_string()))?;
    if status == 401 {
        return Err(CompanionError::Unauthorized);
    }
    if status != 200 {
        return Err(CompanionError::HttpStatus { status, body });
    }
    Ok(serde_json::from_str(&body)?)
}

/// The catalog epoch that `host.last_rev` belongs to. The host is told both, so
/// it can tell that its own database went back. `None` without a revision:
/// revision 0 means "I have nothing", which proves nothing.
fn last_epoch(lib: &Library, host: &CompanionHost) -> Result<Option<String>, CompanionError> {
    if host.last_rev == 0 {
        return Ok(None);
    }
    Ok(lib
        .companion_host_epoch(&host.host_id)?
        .filter(|epoch| !epoch.is_empty()))
}

/// Sends the edits queued for `host` and clears the ones it answered. Returns
/// how many were applied and how many it turned down (kept for 30 days).
pub fn push_outbox(
    lib: &Library,
    host: &CompanionHost,
    client: &CompanionClient,
) -> Result<(usize, usize), CompanionError> {
    let outbox = lib.list_companion_outbox(&host.host_id)?;
    let mut ops_pushed = 0usize;
    let mut ops_skipped = 0usize;

    let queued: HashMap<String, CompanionOutboxEntry> = outbox
        .iter()
        .map(|entry| (entry.op_id.clone(), entry.clone()))
        .collect();
    // The host places an edit by its age, so the age must not depend on whether
    // this device's clock was set meanwhile.
    let (wall_now, steady_now) = (now_millis(), SteadyTime::now());
    let envelopes = outbox
        .into_iter()
        .map(|entry| {
            Ok(CompanionOpEnvelope {
                op: serde_json::from_str::<CompanionOp>(&entry.payload)?,
                op_id: entry.op_id,
                created_at: on_todays_clock(
                    entry.created_at,
                    entry.queued_at.as_ref(),
                    wall_now,
                    steady_now.as_ref(),
                ),
            })
        })
        .collect::<Result<Vec<_>, CompanionError>>()?;
    let known_epoch = last_epoch(lib, host)?;
    let seen = known_epoch.as_deref().map(|epoch| (epoch, host.last_rev));
    for batch in envelopes.chunks(OPS_PER_REQUEST) {
        let resp = client.push_ops(batch, seen)?;
        ops_pushed += resp.applied.len();
        ops_skipped += resp.skipped.len();

        // An edit the host turns down is dropped from the queue, but kept for
        // 30 days with the reason, so a lost edit leaves a trace. The same
        // step stores that this phone must take the full catalog next: it
        // shows a value the host refused, and the host's revision may not move
        // to say so. In memory alone that would not survive a failed fetch or
        // import after this point, and the next sync would hear "unchanged".
        lib.transaction(|lib| {
            for skipped in &resp.skipped {
                if let Some(entry) = queued.get(&skipped.op_id) {
                    lib.record_rejected_companion_op(&host.host_id, entry, &skipped.reason)?;
                }
            }
            if !resp.skipped.is_empty() {
                lib.forget_companion_host_rev(&host.host_id)?;
            }
            let mut settled = resp.applied.clone();
            settled.extend(resp.skipped.iter().map(|s| s.op_id.clone()));
            lib.delete_companion_outbox_ops(&settled)?;
            Ok::<_, CompanionError>(())
        })?;
    }
    lib.prune_rejected_companion_ops(now_millis().saturating_sub(REJECTED_OP_RETENTION_MS))?;
    Ok((ops_pushed, ops_skipped))
}

/// Runs a full two-way sync cycle with `host`:
/// 1. Pushes queued mobile outbox mutations to desktop and clears acknowledged ops.
/// 2. Pulls the desktop catalog delta (if revision changed) and imports it into `lib`.
pub fn sync_with_host(
    lib: &mut Library,
    host: &CompanionHost,
) -> Result<SyncSummary, CompanionError> {
    let client = CompanionClient::new(&host.base_url, &host.token);

    let known_epoch = last_epoch(lib, host)?;
    let (ops_pushed, ops_skipped) = push_outbox(lib, host, &client)?;

    // The desktop turned an edit down, so this phone shows a value the desktop
    // doesn't have. Ask for everything, even if the revision hasn't moved.
    let since_rev = if ops_skipped > 0 { 0 } else { host.last_rev };
    let mut catalog =
        client.fetch_catalog(since_rev, known_epoch.as_deref().filter(|_| since_rev > 0))?;
    // Revision numbers only compare within one epoch. If the host's database
    // was restored or replaced, an equal or lower number means nothing, so
    // take everything. A host that knows this device's epoch has answered with
    // everything already, unless it is one from before that.
    if since_rev > 0
        && catalog.unchanged
        && known_epoch.is_some_and(|known| {
            !catalog.catalog_epoch.is_empty() && known != catalog.catalog_epoch
        })
    {
        catalog = client.fetch_catalog(0, None)?;
    }
    let import = import_catalog(lib, &host.host_id, &catalog)?;

    Ok(SyncSummary {
        host_id: host.host_id.clone(),
        ops_pushed,
        ops_skipped,
        import,
    })
}

/// Ensures a companion track's audio file is cached locally at `host.audio_quality`,
/// downloading it on demand if missing, and enforces the host's LRU cache limit.
///
/// Callers asking for the same track at once, such as the player and the beat
/// analysis, share one download.
pub fn ensure_track_cached(
    lib: &Library,
    host: &CompanionHost,
    track_id: TrackId,
    cache_dir: &Path,
) -> Result<PathBuf, CompanionError> {
    if !is_plain_host_id(&host.host_id) {
        return Err(CompanionError::BadHostId);
    }
    let lock = download_lock(cache_dir, track_id);
    let _downloading = lock.lock().unwrap_or_else(PoisonError::into_inner);
    // A sync can learn of new audio while the old audio downloads. Once more is
    // enough: a desktop file doesn't change every few minutes.
    if let Some(path) = download_track(lib, host, track_id, cache_dir)? {
        return Ok(path);
    }
    download_track(lib, host, track_id, cache_dir)?.ok_or_else(|| {
        CompanionError::Http("the track kept changing on the desktop while it downloaded".into())
    })
}

/// Downloads the track unless it is cached. `None` if a sync brought in other
/// audio for it meanwhile, in which case nothing is kept.
fn download_track(
    lib: &Library,
    host: &CompanionHost,
    track_id: TrackId,
    cache_dir: &Path,
) -> Result<Option<PathBuf>, CompanionError> {
    let ct = lib
        .companion_track_by_local_id(track_id)?
        .ok_or(CompanionError::TrackNotFound(track_id.0))?;

    if let Some(existing) = &ct.cache_path
        && existing.is_file()
        && ct.cache_quality == Some(host.audio_quality)
    {
        lib.touch_companion_track_played(track_id)?;
        return Ok(Some(existing.clone()));
    }

    let client = CompanionClient::new(&host.base_url, &host.token);
    let folder = cache_dir.join(&host.host_id);
    remove_abandoned_downloads(&folder);
    let download = |quality: CompanionAudioQuality, ext: &str| {
        let dest = folder.join(format!("{}-{}.{ext}", ct.remote_track_id, quality.as_str()));
        client
            .download_audio(ct.remote_track_id, quality, &dest)
            .map(|bytes| (dest, bytes))
    };
    let ext = match host.audio_quality {
        CompanionAudioQuality::Original => {
            let track = lib.track(track_id)?;
            Path::new(&track.path)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("audio")
                .to_string()
        }
        CompanionAudioQuality::Opus160 | CompanionAudioQuality::Opus128 => "opus".to_string(),
        CompanionAudioQuality::Aac256 | CompanionAudioQuality::Aac192 => "m4a".to_string(),
    };

    let (dest_path, bytes) = match download(host.audio_quality, &ext) {
        // A desktop from before Opus refuses the quality by name. Its best
        // compact copy stands in, stored as the quality that was asked for so
        // that it isn't downloaded again on every play.
        Err(CompanionError::HttpStatus { status: 400, .. })
            if matches!(
                host.audio_quality,
                CompanionAudioQuality::Opus160 | CompanionAudioQuality::Opus128
            ) =>
        {
            download(CompanionAudioQuality::Aac256, "m4a")?
        }
        other => other?,
    };

    // One step, so that a sync either sees this file and drops it, or has
    // already stored the new hash.
    let kept = lib.transaction(|lib| {
        let now = lib.companion_track_by_local_id(track_id)?;
        if now.is_none_or(|now| now.remote_audio_hash != ct.remote_audio_hash) {
            return Ok::<_, CompanionError>(false);
        }
        lib.update_companion_track_cache(
            track_id,
            Some(&dest_path),
            Some(host.audio_quality),
            bytes,
        )?;
        Ok(true)
    })?;
    if !kept {
        let _ = std::fs::remove_file(&dest_path);
        return Ok(None);
    }
    if let Some(old) = ct.cache_path
        && old != dest_path
    {
        let _ = std::fs::remove_file(old);
    }
    lib.touch_companion_track_played(track_id)?;
    let _ = evict_cache_if_needed(lib, host, Some(track_id));

    Ok(Some(dest_path))
}

/// Deletes what downloads left in `folder` when the app was killed. The cache
/// limit only counts finished files, so nothing else would.
fn remove_abandoned_downloads(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let partial = path
            .extension()
            .is_some_and(|ext| ext.to_string_lossy().starts_with(PARTIAL_PREFIX));
        let abandoned = || {
            entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > ABANDONED_AFTER))
        };
        if partial && abandoned() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The lock held while one track downloads into `cache_dir`.
fn download_lock(cache_dir: &Path, track_id: TrackId) -> Arc<Mutex<()>> {
    type Locks = HashMap<(PathBuf, i64), Weak<Mutex<()>>>;
    static LOCKS: LazyLock<Mutex<Locks>> = LazyLock::new(Mutex::default);
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    locks.retain(|_, lock| lock.strong_count() > 0);
    let key = (cache_dir.to_path_buf(), track_id.0);
    if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::default();
    locks.insert(key, Arc::downgrade(&lock));
    lock
}

/// Tracks in pinned Vibes that still need downloading at the host's quality.
/// Cached files that are gone from disk are forgotten first, so they count.
pub fn pinned_tracks_to_download(
    lib: &Library,
    host: &CompanionHost,
) -> Result<Vec<TrackId>, CompanionError> {
    for track in lib.companion_cached_tracks(&host.host_id)? {
        if !track.cache_path.as_deref().is_some_and(Path::is_file) {
            drop_cached_audio(lib, &track)?;
        }
    }
    Ok(lib
        .list_unfetched_pinned_tracks(&host.host_id, host.audio_quality)?
        .into_iter()
        .map(|track| track.track_id)
        .collect())
}

/// Evicts least-recently-played unpinned cached tracks when total cache bytes
/// exceed `host.cache_limit_mb`. `keep` is the track about to be played: it
/// stays even when pinned Vibes alone fill the limit.
pub fn evict_cache_if_needed(
    lib: &Library,
    host: &CompanionHost,
    keep: Option<TrackId>,
) -> Result<usize, CompanionError> {
    let limit_bytes = host.cache_limit_mb.saturating_mul(1024 * 1024);
    let mut total = lib.companion_cache_total_bytes(&host.host_id)?;
    if total <= limit_bytes {
        return Ok(0);
    }

    let mut evicted = 0usize;
    for candidate in lib.companion_cache_eviction_candidates(&host.host_id)? {
        if total <= limit_bytes {
            break;
        }
        if Some(candidate.track_id) == keep {
            continue;
        }
        drop_cached_audio(lib, &candidate)?;
        total = total.saturating_sub(candidate.cache_bytes);
        evicted += 1;
    }
    Ok(evicted)
}

#[cfg(all(test, feature = "server"))]
mod integration_tests {
    use std::net::{Ipv4Addr, SocketAddr};

    use super::*;
    use crate::server::{CompanionServerConfig, start_server};
    use overtone_library::ScannedTrack;
    use overtone_model::{
        AudioFormat, AudioProperties, MetadataField, ReviewStatus, TrackTags, VibePath,
    };

    #[tokio::test]
    async fn end_to_end_pair_sync_download_and_two_way_mutations() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let desktop_db_path = tmp.path().join("desktop.sqlite");
        let mobile_db_path = tmp.path().join("mobile.sqlite");
        let audio_file = tmp.path().join("dub-plate.flac");
        std::fs::write(&audio_file, b"FAKE_FLAC_PAYLOAD_BYTES_1234567890").expect("write audio");

        // 1. Seed desktop library with one track + one vibe.
        let desktop_track_id = {
            let mut desktop_lib = Library::open(&desktop_db_path).expect("open desktop");
            let (tid, _) = desktop_lib
                .upsert_scanned(&ScannedTrack {
                    path: audio_file.to_string_lossy().into_owned(),
                    file_size: 34,
                    modified_at: 1000,
                    audio_hash: Some("blake3-payload-v1:1234".to_string()),
                    properties: AudioProperties {
                        format: Some(AudioFormat::Flac),
                        sample_rate_hz: Some(44_100),
                        bit_depth: Some(16),
                        channels: Some(2),
                        bitrate_kbps: None,
                        duration_ms: Some(180_000),
                    },
                    tags: TrackTags {
                        title: Some("Dub Plate".to_string()),
                        artist: Some("Overtone".to_string()),
                        ..TrackTags::default()
                    },
                    embedded: overtone_model::EmbeddedKeyBpm::default(),
                })
                .expect("upsert");
            let vibe = desktop_lib
                .create_vibe(&VibePath::parse("Warmup").expect("vibe"))
                .expect("create vibe");
            desktop_lib.assign_vibe(&[tid], vibe.id).expect("assign");
            desktop_lib
                .save_quality_report(
                    tid,
                    &overtone_model::QualityReport {
                        verdict: overtone_model::QualityVerdict::Warning,
                        cutoff_hz: Some(16_000.0),
                        confidence: Some(0.85),
                        reason: Some("test".to_string()),
                        analyzer_version: 1,
                        analyzed_at: 1000,
                        review: ReviewStatus::Unreviewed,
                        reviewed_at: None,
                        spectral_verdict: None,
                        spectral_confidence: None,
                        model: None,
                    },
                )
                .expect("save quality");
            tid
        };

        // 2. Start desktop companion server on an ephemeral localhost port.
        let handle = start_server(CompanionServerConfig {
            library_path: desktop_db_path.clone(),
            host_id: "mac-host-1".to_string(),
            host_name: "Jackson's MacBook Air".to_string(),
            transcode_cache_dir: tmp.path().join("transcode-cache"),
            transcode_cache_limit_bytes: crate::transcode::DEFAULT_CACHE_LIMIT_BYTES,
            bind_addr: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            max_concurrent_transcodes: 2,
            epoch_marker: None,
        })
        .await
        .expect("start server");

        let base_url = format!("http://127.0.0.1:{}", handle.port());
        let pairing = handle.create_pairing().expect("pairing");

        // 3. Pair mobile client using the 6-digit code.
        let pair_resp = tokio::task::spawn_blocking({
            let base_url = base_url.clone();
            let code = pairing.code.clone();
            move || CompanionClient::pair(&base_url, &code, "Galaxy S25")
        })
        .await
        .expect("join")
        .expect("pair");
        assert_eq!(pair_resp.host_id, "mac-host-1");

        // Reusing the single-use code must fail.
        let reuse = tokio::task::spawn_blocking({
            let base_url = base_url.clone();
            let code = pairing.code.clone();
            move || CompanionClient::pair(&base_url, &code, "Second Phone")
        })
        .await
        .expect("join");
        assert!(matches!(reuse, Err(CompanionError::InvalidPairingCode)));

        // 4. Sync catalog onto mobile + download audio into mobile cache.
        let cache_dir = tmp.path().join("mobile-cache");
        let (mobile_track_id, cached_path) = tokio::task::spawn_blocking({
            let mobile_db_path = mobile_db_path.clone();
            let base_url = base_url.clone();
            let token = pair_resp.token.clone();
            let cache_dir = cache_dir.clone();
            move || {
                let mut mobile_lib = Library::open(&mobile_db_path).expect("open mobile");
                let host = mobile_lib
                    .upsert_companion_host("mac-host-1", "Jackson's MacBook Air", &base_url, &token)
                    .expect("save host");

                let summary = sync_with_host(&mut mobile_lib, &host).expect("sync");
                assert_eq!(summary.import.tracks_imported, 1);
                assert_eq!(summary.import.vibes_synced, 1);

                let tracks = mobile_lib.tracks().expect("tracks");
                assert_eq!(tracks.len(), 1);
                assert_eq!(tracks[0].tags.title.as_deref(), Some("Dub Plate"));
                assert_eq!(tracks[0].vibes.len(), 1);

                let local_tid = tracks[0].id;
                let cached =
                    ensure_track_cached(&mobile_lib, &host, local_tid, &cache_dir).expect("cache");
                (local_tid, cached)
            }
        })
        .await
        .expect("join");

        assert_eq!(
            std::fs::read(&cached_path).expect("read cached"),
            b"FAKE_FLAC_PAYLOAD_BYTES_1234567890"
        );

        // 5. Queue mobile mutations (new Vibe + assign + review + metadata override) and sync back.
        tokio::task::spawn_blocking({
            let mobile_db_path = mobile_db_path.clone();
            move || {
                let mut mobile_lib = Library::open(&mobile_db_path).expect("open mobile");
                let host = mobile_lib
                    .companion_host("mac-host-1")
                    .expect("get host")
                    .expect("host");
                let ct = mobile_lib
                    .companion_track_by_local_id(mobile_track_id)
                    .expect("ct")
                    .expect("some");

                let ops = [
                    CompanionOp::VibeCreate {
                        path: "Peak Time".to_string(),
                    },
                    CompanionOp::VibeAssign {
                        remote_track_id: ct.remote_track_id,
                        vibe_slug: "peak-time".to_string(),
                        vibe_id: None,
                    },
                    CompanionOp::SetReview {
                        remote_track_id: ct.remote_track_id,
                        review: ReviewStatus::VerifiedOk,
                    },
                    CompanionOp::SetFieldOverride {
                        remote_track_id: ct.remote_track_id,
                        field: MetadataField::Label,
                        value: Some("Overtone Records".to_string()),
                    },
                ];
                for (i, op) in ops.iter().enumerate() {
                    mobile_lib
                        .enqueue_companion_op(
                            &format!("op-{i}"),
                            &host.host_id,
                            op.kind_str(),
                            op.remote_track_id(),
                            &serde_json::to_string(op).expect("json"),
                        )
                        .expect("enqueue");
                }

                let summary = sync_with_host(&mut mobile_lib, &host).expect("sync back");
                assert_eq!(summary.ops_pushed, 4);
                assert_eq!(summary.ops_skipped, 0);
                assert_eq!(
                    mobile_lib
                        .companion_outbox_count(&host.host_id)
                        .expect("outbox"),
                    0
                );
            }
        })
        .await
        .expect("join");

        // 6. Verify all mobile edits landed in the desktop SQLite library!
        let desktop_lib = Library::open(&desktop_db_path).expect("open desktop");
        let desktop_track = desktop_lib.track(desktop_track_id).expect("track");
        assert_eq!(desktop_track.vibes.len(), 2);
        assert_eq!(
            desktop_track.quality.expect("quality").review,
            ReviewStatus::VerifiedOk
        );
        let label = desktop_lib
            .field_value(desktop_track_id, MetadataField::Label)
            .expect("label");
        assert_eq!(label.value.as_deref(), Some("Overtone Records"));

        handle.shutdown();
    }
}

#[cfg(test)]
mod resumable_tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn read_http_request(stream: &mut std::net::TcpStream) -> String {
        let mut reader = BufReader::new(stream);
        let mut request = String::new();
        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read request line");
            if read == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            request.push_str(&line);
        }
        request
    }

    #[test]
    fn resumable_download_stops_after_one_416_retry() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let requests = Arc::new(AtomicUsize::new(0));
        let requests_server = Arc::clone(&requests);

        let server = std::thread::spawn(move || {
            let mut seen_headers = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                requests_server.fetch_add(1, Ordering::SeqCst);
                seen_headers.push(read_http_request(&mut stream));
                let body = "range not satisfiable";
                let response = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).expect("write");
            }
            seen_headers
        });

        let dir = tempfile::TempDir::new().expect("tempdir");
        let dest = dir.path().join("track.flac");
        std::fs::write(&dest, b"stale-partial").expect("seed partial");
        std::fs::write(version_tag_path(&dest), "\"etag-v1\"").expect("seed etag");

        let client = CompanionClient::new(format!("http://{addr}"), "token");
        let err = client
            .download_original_resumable(7, &dest)
            .expect_err("double 416 must fail without recursing");

        match err {
            CompanionError::HttpStatus { status, body } => {
                assert_eq!(status, 416);
                assert_eq!(body, "range not satisfiable");
            }
            other => panic!("expected HttpStatus 416, got {other:?}"),
        }

        let seen_headers = server.join().expect("server thread");
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        assert!(
            seen_headers[0]
                .to_ascii_lowercase()
                .contains("range: bytes=13-"),
            "first attempt sends Range: {}",
            seen_headers[0]
        );
        assert!(
            !seen_headers[1].to_ascii_lowercase().contains("range:"),
            "retry clears partial state and omits Range: {}",
            seen_headers[1]
        );
        assert!(!dest.exists(), "partial file removed on 416 reset");
        assert!(
            !version_tag_path(&dest).exists(),
            "etag file removed on 416 reset"
        );
    }

    #[test]
    fn resumable_download_recovers_after_single_416() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = std::thread::spawn(move || {
            let (mut first, _) = listener.accept().expect("accept 1");
            let _ = read_http_request(&mut first);
            first
                .write_all(b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .expect("write 416");

            let (mut second, _) = listener.accept().expect("accept 2");
            let req = read_http_request(&mut second);
            assert!(!req.to_ascii_lowercase().contains("range:"), "{req}");
            let payload = b"fresh-audio-bytes";
            let response = format!(
                "HTTP/1.1 200 OK\r\nETag: \"etag-v2\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            second.write_all(response.as_bytes()).expect("write header");
            second.write_all(payload).expect("write body");
        });

        let dir = tempfile::TempDir::new().expect("tempdir");
        let dest = dir.path().join("track.flac");
        std::fs::write(&dest, b"too-long-partial-file").expect("seed partial");
        std::fs::write(version_tag_path(&dest), "\"etag-v1\"").expect("seed etag");

        let client = CompanionClient::new(format!("http://{addr}"), "token");
        let size = client
            .download_original_resumable(7, &dest)
            .expect("retry succeeds");
        server.join().expect("server thread");

        assert_eq!(size, 17);
        assert_eq!(std::fs::read(&dest).expect("read"), b"fresh-audio-bytes");
        assert!(!version_tag_path(&dest).exists());
    }
}
