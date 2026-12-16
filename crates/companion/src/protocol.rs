//! Wire types shared between the desktop companion server and mobile client.

use overtone_library::CompanionAudioQuality;
use overtone_model::{
    AudioProperties, GridReview, KeyBpmReading, LoudnessReport, MetadataField, QualityReport,
    ReviewStatus, TrackTags, UnixMillis,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Companion HTTP protocol version.
pub const PROTOCOL_VERSION: u32 = 1;

/// Response from `GET /v1/identity`, the one request that needs no token. A
/// phone asks it which host is at an address before it sends a pairing code
/// there. The ID is random and says nothing about the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityResponse {
    pub host_id: String,
}

/// Response from `GET /v1/health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HealthResponse {
    pub protocol_version: u32,
    pub host_id: String,
    pub host_name: String,
    pub server_rev: u64,
    pub track_count: u64,
    pub transcode_available: bool,
}

/// Payload encoded into the desktop pairing QR code and displayed as a fallback
/// host + short code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PairingPayload {
    pub protocol_version: u32,
    pub host_id: String,
    pub host_name: String,
    /// Reachable `http://<ip>:<port>` URLs (LAN IPv4 and Tailscale if present).
    pub urls: Vec<String>,
    /// Single-use 6-digit pairing code.
    pub code: String,
    /// Expiration timestamp in Unix milliseconds.
    pub expires_at: UnixMillis,
}

/// Request body for `POST /v1/pair`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRequest {
    pub code: String,
    pub device_name: String,
    /// The desktop the phone means to pair with, when it knows. Any other
    /// desktop refuses without using up its code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    /// The phone's token from an earlier pairing with this desktop, which the
    /// new one replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_token: Option<String>,
}

/// Response body from `POST /v1/pair`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponse {
    pub host_id: String,
    pub host_name: String,
    pub device_id: String,
    pub token: String,
}

/// A Vibe exported in the catalog snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogVibe {
    /// The desktop's ID for the Vibe, which stays the same when it is renamed.
    pub remote_vibe_id: i64,
    pub path: String,
    pub slug: String,
    pub created_at: UnixMillis,
}

/// A user or accepted-lookup field override exported in the catalog snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogFieldOverride {
    pub field: MetadataField,
    pub value: Option<String>,
}

/// A desktop track exported in the catalog snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogTrack {
    pub remote_track_id: i64,
    pub file_name: String,
    pub file_size: u64,
    pub modified_at: UnixMillis,
    pub audio_hash: Option<String>,
    pub properties: AudioProperties,
    pub tags: TrackTags,
    /// Every key and BPM source the desktop knows for the track.
    pub key_bpm: Vec<KeyBpmReading>,
    pub grid_review: Option<GridReview>,
    pub vibe_slugs: Vec<String>,
    pub quality: Option<QualityReport>,
    pub loudness: Option<LoudnessReport>,
    pub field_overrides: Vec<CatalogFieldOverride>,
    /// When the desktop computed the waveform; `None` if it has none.
    pub waveform_at: Option<UnixMillis>,
    pub added_at: UnixMillis,
    pub missing_since: Option<UnixMillis>,
}

/// Response body from `GET /v1/catalog`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogResponse {
    pub protocol_version: u32,
    pub host_id: String,
    pub server_rev: u64,
    pub unchanged: bool,
    pub vibes: Vec<CatalogVibe>,
    pub tracks: Vec<CatalogTrack>,
}

/// One mobile mutation queued in `companion_outbox` and sent via `POST /v1/ops`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompanionOp {
    VibeCreate {
        path: String,
    },
    VibeRename {
        old_slug: String,
        new_path: String,
    },
    VibeDelete {
        slug: String,
    },
    VibeAssign {
        remote_track_id: i64,
        vibe_slug: String,
    },
    VibeUnassign {
        remote_track_id: i64,
        vibe_slug: String,
    },
    SetReview {
        remote_track_id: i64,
        review: ReviewStatus,
    },
    SetFieldOverride {
        remote_track_id: i64,
        field: MetadataField,
        value: Option<String>,
    },
    ClearFieldOverride {
        remote_track_id: i64,
        field: MetadataField,
    },
}

impl CompanionOp {
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::VibeCreate { .. } => "vibe_create",
            Self::VibeRename { .. } => "vibe_rename",
            Self::VibeDelete { .. } => "vibe_delete",
            Self::VibeAssign { .. } => "vibe_assign",
            Self::VibeUnassign { .. } => "vibe_unassign",
            Self::SetReview { .. } => "set_review",
            Self::SetFieldOverride { .. } => "set_field_override",
            Self::ClearFieldOverride { .. } => "clear_field_override",
        }
    }
}

/// Envelope around a [`CompanionOp`] with its idempotency ID and client timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionOpEnvelope {
    pub op_id: String,
    pub created_at: UnixMillis,
    pub op: CompanionOp,
}

/// Request body for `POST /v1/ops`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpsBatchRequest {
    /// The phone's clock when it sent the batch. The desktop subtracts each
    /// op's `created_at` from it to learn the edit's age, so a phone whose
    /// clock is wrong still has its edits ordered correctly.
    pub sent_at: UnixMillis,
    pub ops: Vec<CompanionOpEnvelope>,
}

/// An operation the desktop host will never apply (for example, the track no
/// longer exists there, or the desktop has a newer edit), so the mobile client can still clear it from its outbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedOp {
    pub op_id: String,
    pub reason: String,
}

/// Response body from `POST /v1/ops`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpsBatchResponse {
    pub applied: Vec<String>,
    pub skipped: Vec<SkippedOp>,
    pub server_rev: u64,
}

/// Query parameters for `GET /v1/tracks/{id}/audio`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct AudioQuery {
    #[serde(default = "default_quality")]
    pub quality: CompanionAudioQuality,
}

const fn default_quality() -> CompanionAudioQuality {
    CompanionAudioQuality::Original
}
