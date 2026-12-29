//! Wire types shared between the desktop companion server and mobile client.

use overtone_library::CompanionAudioQuality;
use overtone_model::{
    AudioProperties, GridReview, KeyBpmReading, LoudnessReport, MetadataField, MusicSummary,
    QualityReport, ReviewStatus, TrackTags, UnixMillis,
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

/// What a phone's scanner expects at the start of a pairing QR code.
pub const PAIRING_LINK_PREFIX: &str = "overtone://pair?";

impl PairingPayload {
    /// The text of the pairing QR code:
    /// `overtone://pair?host=<id>&code=<6 digits>&url=<address>&url=<address>`.
    /// `http://` is left off the addresses to keep the code small (an `https`
    /// address keeps its scheme). The phone reads it with `parsePairingLink`
    /// in `app/src/lib/companion.ts`, and both sides test against the same
    /// example. Only characters outside letters, digits, and `-._~:/` are
    /// percent-encoded, which the phone's `URLSearchParams` decodes.
    #[must_use]
    pub fn to_link(&self) -> String {
        let mut link = format!(
            "{PAIRING_LINK_PREFIX}host={}&code={}",
            encode_query_value(&self.host_id),
            encode_query_value(&self.code)
        );
        for url in &self.urls {
            link.push_str("&url=");
            link.push_str(&encode_query_value(
                url.strip_prefix("http://").unwrap_or(url),
            ));
        }
        link
    }
}

fn encode_query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~:/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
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
    /// When the desktop made the track's map (sections, drops, instruments),
    /// fetched from `/v1/tracks/{id}/music-map`; `None` if it has none.
    /// Missing from desktops that predate map sync.
    #[serde(default)]
    pub music_map_at: Option<UnixMillis>,
    pub added_at: UnixMillis,
    pub missing_since: Option<UnixMillis>,
}

/// Response body from `GET /v1/tracks/{id}/music-map`: the desktop's stored
/// track map, which the phone stores as it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MusicMapResponse {
    /// Which analyzer made the map, such as Apple's Music Understanding.
    pub algorithm: String,
    pub version: u32,
    pub os_build: String,
    /// The audio the map was made from.
    pub audio_hash: Option<String>,
    /// When the desktop made it: the catalog's `music_map_at`.
    pub analyzed_at: UnixMillis,
    pub summary: Option<MusicSummary>,
    /// The map in the desktop's stored form.
    pub map: serde_json::Value,
}

/// Audio formats added to the catalog since its first version, comma-separated,
/// as a client sends them in `formats` to say that it knows them. An app from
/// before a format fails to read a catalog that names it, so the host calls
/// those tracks `other` for a client that doesn't list them.
pub const CATALOG_FORMATS: &str = "opus,vorbis";

/// Response body from `GET /v1/catalog`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogResponse {
    pub protocol_version: u32,
    pub host_id: String,
    pub server_rev: u64,
    /// Names this database's history of revisions. Revision numbers only
    /// compare within one epoch, so a client that sees a new one takes a full
    /// catalog. Empty from a host that predates it.
    #[serde(default)]
    pub catalog_epoch: String,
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
    // The Vibe ops name the Vibe by the host's `remote_vibe_id` when the
    // sender knows it, and by slug otherwise. A slug changes when anyone
    // renames the Vibe, so an op queued before a rename would fail. Hosts that
    // predate `vibe_id` ignore it and use the slug.
    VibeRename {
        old_slug: String,
        new_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vibe_id: Option<i64>,
    },
    VibeDelete {
        slug: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vibe_id: Option<i64>,
    },
    VibeAssign {
        remote_track_id: i64,
        vibe_slug: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vibe_id: Option<i64>,
    },
    VibeUnassign {
        remote_track_id: i64,
        vibe_slug: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vibe_id: Option<i64>,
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
    /// This op with the host's ID for the Vibe it names. Ops that name no Vibe
    /// are returned as they are.
    #[must_use]
    pub fn with_vibe_id(mut self, id: Option<i64>) -> Self {
        match &mut self {
            Self::VibeRename { vibe_id, .. }
            | Self::VibeDelete { vibe_id, .. }
            | Self::VibeAssign { vibe_id, .. }
            | Self::VibeUnassign { vibe_id, .. } => *vibe_id = id,
            _ => {}
        }
        self
    }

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

    /// The host's track ID this op targets, if it is track-scoped.
    #[must_use]
    pub const fn remote_track_id(&self) -> Option<i64> {
        match self {
            Self::VibeCreate { .. } | Self::VibeRename { .. } | Self::VibeDelete { .. } => None,
            Self::VibeAssign {
                remote_track_id, ..
            }
            | Self::VibeUnassign {
                remote_track_id, ..
            }
            | Self::SetReview {
                remote_track_id, ..
            }
            | Self::SetFieldOverride {
                remote_track_id, ..
            }
            | Self::ClearFieldOverride {
                remote_track_id, ..
            } => Some(*remote_track_id),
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
    /// The catalog epoch the sender last synced with, and `last_rev` the
    /// revision it stored with it. A sender that saw a higher revision of the
    /// host's current epoch than the host has proves the host's database went
    /// back (a restored backup). A sender of another epoch holds IDs from
    /// before the host's current one, so its Vibe ops are resolved by slug.
    /// Left out by a sender that has no revision stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_epoch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_rev: Option<u64>,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The same text `parsePairingLink` is tested with in
    /// `app/src/lib/companion.test.ts`.
    pub(crate) const GOLDEN_LINK: &str = "overtone://pair?host=3f9c2a1e-7b44-4d0e-9a51-0c2e6d7a8b19&code=654321&url=10.0.0.5:4242&url=https://pi.tail1234.ts.net";

    fn payload(urls: &[&str]) -> PairingPayload {
        PairingPayload {
            protocol_version: PROTOCOL_VERSION,
            host_id: "3f9c2a1e-7b44-4d0e-9a51-0c2e6d7a8b19".to_owned(),
            host_name: "Pi".to_owned(),
            urls: urls.iter().map(ToString::to_string).collect(),
            code: "654321".to_owned(),
            expires_at: 0,
        }
    }

    #[test]
    fn the_pairing_link_matches_what_the_phone_parses() {
        let link = payload(&["http://10.0.0.5:4242", "https://pi.tail1234.ts.net"]).to_link();
        assert_eq!(link, GOLDEN_LINK);
    }

    #[test]
    fn odd_characters_in_a_link_are_percent_encoded() {
        let link = payload(&["http://a b&c:1"]).to_link();
        assert!(link.ends_with("&url=a%20b%26c:1"), "{link}");
    }
}
