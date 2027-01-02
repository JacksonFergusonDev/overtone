//! Pure `ureq` HTTP client for talking to a paired Overtone companion server.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use overtone_library::CompanionAudioQuality;
use overtone_model::{HostId, RemoteTrackId, Secret, SetSheet, now_millis};

use crate::protocol::{
    CATALOG_FORMATS, CatalogResponse, CompanionOpEnvelope, HealthResponse, IdentityResponse,
    MusicMapResponse, OpsBatchRequest, OpsBatchResponse, PairRequest, PairResponse,
    SetSheetsResponse,
};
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

/// Start of the extension of a download that hasn't finished.
pub(super) const PARTIAL_PREFIX: &str = "part-";

fn agent(read_timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(read_timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

/// HTTP client for talking to a paired desktop Overtone companion server.
#[derive(Debug, Clone)]
pub struct CompanionClient {
    base_url: String,
    token: Secret,
    agent: ureq::Agent,
    audio_agent: ureq::Agent,
}

impl CompanionClient {
    pub fn new(base_url: impl Into<String>, token: &Secret) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        Self {
            base_url,
            token: token.clone(),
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
    pub fn host_id_at(base_url: &str) -> Result<HostId, CompanionError> {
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
        format!("Bearer {}", self.token.expose())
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
        remote_track_id: RemoteTrackId,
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

    /// The desktop's planned sets, or `None` from one that predates them.
    pub fn fetch_set_sheets(&self) -> Result<Option<Vec<SetSheet>>, CompanionError> {
        let url = format!("{}/v1/set-sheets", self.base_url);
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header())
            .call()
            .map_err(|e| CompanionError::Http(e.to_string()))?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        let response: SetSheetsResponse = parse_json_response(&mut resp)?;
        Ok(Some(response.sheets))
    }

    pub fn fetch_waveform(
        &self,
        remote_track_id: RemoteTrackId,
    ) -> Result<Option<Vec<u8>>, CompanionError> {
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
        remote_track_id: RemoteTrackId,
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
        remote_track_id: RemoteTrackId,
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
    fn debug_output_hides_the_token() {
        let client = CompanionClient::new("http://127.0.0.1:9", &Secret::new("hunter2"));
        let debug = format!("{client:?}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert_eq!(client.auth_header(), "Bearer hunter2");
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

        let client = CompanionClient::new(format!("http://{addr}"), &Secret::new("token"));
        let err = client
            .download_original_resumable(RemoteTrackId(7), &dest)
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

        let client = CompanionClient::new(format!("http://{addr}"), &Secret::new("token"));
        let size = client
            .download_original_resumable(RemoteTrackId(7), &dest)
            .expect("retry succeeds");
        server.join().expect("server thread");

        assert_eq!(size, 17);
        assert_eq!(std::fs::read(&dest).expect("read"), b"fresh-audio-bytes");
        assert!(!version_tag_path(&dest).exists());
    }
}
