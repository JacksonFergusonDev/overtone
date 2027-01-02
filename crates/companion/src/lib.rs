//! Desktop-to-mobile companion sync protocol, client, and embedded HTTP server.
//!
//! Desktop builds enable the default `server` feature to host the local HTTP
//! API via `axum` and optionally transcode lossless audio to AAC M4A via
//! `overtone-ffmpeg`. Mobile builds disable default features so only the
//! `ureq`-based sync client and shared protocol types compile.

pub mod catalog;
pub mod client;
pub mod edits;
pub mod maps;
pub mod outbox;
pub mod protocol;
pub mod set_sheets;
pub mod token;

#[cfg(feature = "server")]
pub mod epoch;
#[cfg(feature = "mirror")]
pub mod mirror;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "server")]
pub mod transcode;

use std::path::{Component, Path, PathBuf};

use overtone_library::{Library, LibraryError};
use overtone_model::{HostId, RemoteTrackId, TrackId};
use thiserror::Error;
use uuid::Uuid;

/// Library setting holding this machine's persistent companion host ID.
pub const HOST_ID_SETTING_KEY: &str = "companion_host_id";

/// The persistent random ID that tells phones which host they paired with,
/// created on first use. The desktop app and `overtone-server` share this.
pub fn ensure_host_id(library: &Library) -> Result<HostId, LibraryError> {
    if let Some(existing) = library.setting::<HostId>(HOST_ID_SETTING_KEY)?
        && !existing.as_str().is_empty()
    {
        return Ok(existing);
    }
    let id = HostId::new(Uuid::new_v4().to_string());
    library.set_setting(HOST_ID_SETTING_KEY, &id)?;
    Ok(id)
}

/// The machine's host name, falling back to `fallback` when unavailable or blank.
#[cfg(feature = "server")]
#[must_use]
pub fn default_host_name(fallback: &str) -> String {
    sysinfo::System::host_name()
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

/// Whether `host_id` is a plain name, safe to use as one folder's name. A host
/// picks its own ID and a phone keeps its downloads in a folder named after
/// it, so an ID such as `..` would reach outside the downloads.
#[must_use]
pub fn is_plain_host_id(host_id: &HostId) -> bool {
    let mut parts = Path::new(host_id.as_str()).components();
    matches!(parts.next(), Some(Component::Normal(name)) if name == host_id.as_str())
        && parts.next().is_none()
}

pub use catalog::{SyncImportStats, apply_ops, export_catalog, import_catalog};
pub use client::{
    CompanionClient, SyncSummary, ensure_track_cached, evict_cache_if_needed,
    pinned_tracks_to_download, push_outbox, sync_with_host,
};
pub use maps::{MapFetch, fetch_music_map};
pub use protocol::{
    CatalogFieldOverride, CatalogResponse, CatalogTrack, CatalogVibe, CompanionOp,
    CompanionOpEnvelope, HealthResponse, MusicMapResponse, OpsBatchRequest, OpsBatchResponse,
    PROTOCOL_VERSION, PairRequest, PairResponse, PairingPayload, SetSheetsResponse, SkippedOp,
};
#[cfg(feature = "server")]
pub use server::{
    CompanionServerConfig, CompanionServerHandle, reachable_urls, start_pairing, start_server,
};
pub use set_sheets::export_set_sheets;

#[derive(Debug, Error)]
pub enum CompanionError {
    #[error("library error: {0}")]
    Library(#[from] overtone_library::LibraryError),
    #[error("HTTP request failed: {0}")]
    Http(String),
    #[error("server returned HTTP {status}: {body}")]
    HttpStatus { status: u16, body: String },
    #[error("invalid JSON payload: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid pairing code or expired pairing session")]
    InvalidPairingCode,
    #[error("{0} is another desktop, not the one this pairing is for")]
    OtherDesktop(String),
    #[error("the desktop answered with an ID that can't be used")]
    BadHostId,
    #[error("unauthorized companion token")]
    Unauthorized,
    #[error("track {0} not found")]
    TrackNotFound(RemoteTrackId),
    /// A track of this library that isn't from a paired host.
    #[error("track {id} not found", id = .0.0)]
    NotACompanionTrack(TrackId),
    #[error("host {0} not found")]
    HostNotFound(HostId),
    #[error("transcode failed: {0}")]
    Transcode(String),
    /// The file is still being written, or was changed while it was read.
    #[error("the file for track {id} is being changed; try again in a minute", id = .0.0)]
    SourceChanging(TrackId),
    #[error("server error: {0}")]
    Server(String),
    #[error("can't use the mirror folder {path}: {reason}", path = .path.display())]
    MirrorFolder { path: PathBuf, reason: String },
    /// A track that can't be mirrored, in words for the user.
    #[error("{0}")]
    Mirror(String),
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn default_host_name_returns_non_empty_name() {
        let name = default_host_name("Overtone Fallback");
        assert!(!name.trim().is_empty());
    }
}
