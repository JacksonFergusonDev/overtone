//! Wire types shared between the desktop companion server and mobile client.

use overtone_library::CompanionAudioQuality;
use overtone_model::{
    AudioProperties, CompanionOpKind, DeviceId, GridReview, HostId, KeyBpmReading, LoudnessReport,
    MetadataField, MusicSummary, OpId, QualityReport, RemoteTrackId, RemoteVibeId, ReviewStatus,
    Secret, SetSheet, TrackTags, UnixMillis,
};
use serde::{Deserialize, Serialize, Serializer};
use ts_rs::TS;

/// Companion HTTP protocol version.
pub const PROTOCOL_VERSION: u32 = 1;

/// Response from `GET /v1/identity`, the one request that needs no token. A
/// phone asks it which host is at an address before it sends a pairing code
/// there. The ID is random and says nothing about the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityResponse {
    pub host_id: HostId,
}

/// Response from `GET /v1/health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HealthResponse {
    pub protocol_version: u32,
    pub host_id: HostId,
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
    pub host_id: HostId,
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
            encode_query_value(self.host_id.as_str()),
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
    pub host_id: Option<HostId>,
    /// The phone's token from an earlier pairing with this desktop, which the
    /// new one replaces.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "send_optional_token"
    )]
    pub previous_token: Option<Secret>,
}

/// Response body from `POST /v1/pair`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponse {
    pub host_id: HostId,
    pub host_name: String,
    pub device_id: DeviceId,
    #[serde(serialize_with = "send_token")]
    pub token: Secret,
}

/// Pairing is the one exchange that puts a token in a JSON body.
fn send_token<S: Serializer>(token: &Secret, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(token.expose())
}

#[allow(clippy::ref_option)] // The signature serde calls.
fn send_optional_token<S: Serializer>(
    token: &Option<Secret>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    token.as_ref().map(Secret::expose).serialize(serializer)
}

/// A Vibe exported in the catalog snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogVibe {
    /// The desktop's ID for the Vibe, which stays the same when it is renamed.
    pub remote_vibe_id: RemoteVibeId,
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
    pub remote_track_id: RemoteTrackId,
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

/// Response body from `GET /v1/set-sheets`: every planned set, for the phone to
/// show. Hosts that predate it answer 404.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetSheetsResponse {
    pub sheets: Vec<SetSheet>,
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
    pub host_id: HostId,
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
        vibe_id: Option<RemoteVibeId>,
    },
    VibeDelete {
        slug: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vibe_id: Option<RemoteVibeId>,
    },
    VibeAssign {
        remote_track_id: RemoteTrackId,
        vibe_slug: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vibe_id: Option<RemoteVibeId>,
    },
    VibeUnassign {
        remote_track_id: RemoteTrackId,
        vibe_slug: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vibe_id: Option<RemoteVibeId>,
    },
    SetReview {
        remote_track_id: RemoteTrackId,
        review: ReviewStatus,
    },
    SetFieldOverride {
        remote_track_id: RemoteTrackId,
        field: MetadataField,
        value: Option<String>,
    },
    ClearFieldOverride {
        remote_track_id: RemoteTrackId,
        field: MetadataField,
    },
}

impl CompanionOp {
    /// This op with the host's ID for the Vibe it names. Ops that name no Vibe
    /// are returned as they are.
    #[must_use]
    pub fn with_vibe_id(mut self, id: Option<RemoteVibeId>) -> Self {
        match &mut self {
            Self::VibeRename { vibe_id, .. }
            | Self::VibeDelete { vibe_id, .. }
            | Self::VibeAssign { vibe_id, .. }
            | Self::VibeUnassign { vibe_id, .. } => *vibe_id = id,
            _ => {}
        }
        self
    }

    #[must_use]
    pub const fn kind(&self) -> CompanionOpKind {
        match self {
            Self::VibeCreate { .. } => CompanionOpKind::VibeCreate,
            Self::VibeRename { .. } => CompanionOpKind::VibeRename,
            Self::VibeDelete { .. } => CompanionOpKind::VibeDelete,
            Self::VibeAssign { .. } => CompanionOpKind::VibeAssign,
            Self::VibeUnassign { .. } => CompanionOpKind::VibeUnassign,
            Self::SetReview { .. } => CompanionOpKind::SetReview,
            Self::SetFieldOverride { .. } => CompanionOpKind::SetFieldOverride,
            Self::ClearFieldOverride { .. } => CompanionOpKind::ClearFieldOverride,
        }
    }

    /// The host's track ID this op targets, if it is track-scoped.
    #[must_use]
    pub const fn remote_track_id(&self) -> Option<RemoteTrackId> {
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
    pub op_id: OpId,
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
    pub op_id: OpId,
    pub reason: String,
}

/// Response body from `POST /v1/ops`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpsBatchResponse {
    pub applied: Vec<OpId>,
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
            host_id: HostId::new("3f9c2a1e-7b44-4d0e-9a51-0c2e6d7a8b19"),
            host_name: "Pi".to_owned(),
            urls: urls.iter().map(ToString::to_string).collect(),
            code: "654321".to_owned(),
            expires_at: 0,
        }
    }

    /// The name stored in the queue is the one the edit is sent with.
    #[test]
    fn an_edits_kind_matches_its_json() {
        let track = r#""remote_track_id":1"#;
        let ops = [
            r#"{"kind":"vibe_create","path":"a"}"#.to_owned(),
            r#"{"kind":"vibe_rename","old_slug":"a","new_path":"b"}"#.to_owned(),
            r#"{"kind":"vibe_delete","slug":"a"}"#.to_owned(),
            format!(r#"{{"kind":"vibe_assign",{track},"vibe_slug":"a"}}"#),
            format!(r#"{{"kind":"vibe_unassign",{track},"vibe_slug":"a"}}"#),
            format!(r#"{{"kind":"set_review",{track},"review":"verified_ok"}}"#),
            format!(r#"{{"kind":"set_field_override",{track},"field":"title","value":null}}"#),
            format!(r#"{{"kind":"clear_field_override",{track},"field":"title"}}"#),
        ];
        let kinds = ops.each_ref().map(|json| {
            let op: CompanionOp = serde_json::from_str(json).expect("op");
            let sent = serde_json::to_value(&op).expect("json");
            assert_eq!(sent["kind"], op.kind().as_str());
            op.kind()
        });
        assert_eq!(kinds, CompanionOpKind::ALL);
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

    /// Parses `json` as `T`, checks that it is `value`, and checks that it is
    /// written back byte for byte.
    fn assert_wire<T>(json: &str, value: &T)
    where
        T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        assert_eq!(&serde_json::from_str::<T>(json).expect("parse"), value);
        assert_eq!(serde_json::to_string(value).expect("json"), json);
    }

    #[test]
    fn debug_output_hides_tokens() {
        let response = PairResponse {
            host_id: HostId::new("mac"),
            host_name: "Mac".to_owned(),
            device_id: DeviceId::new("d-1"),
            token: Secret::new("new-hunter2"),
        };
        let request = PairRequest {
            code: "654321".to_owned(),
            device_name: "Phone".to_owned(),
            host_id: None,
            previous_token: Some(Secret::new("old-hunter2")),
        };
        let debug = format!("{response:?} {request:?}");
        assert!(!debug.contains("hunter2"), "{debug}");
    }

    /// Phones and hosts on older versions read and write exactly this text.
    #[test]
    fn ids_are_plain_numbers_and_strings_on_the_wire() {
        assert_wire(
            r#"{"code":"654321","device_name":"Phone","host_id":"mac"}"#,
            &PairRequest {
                code: "654321".to_owned(),
                device_name: "Phone".to_owned(),
                host_id: Some(HostId::new("mac")),
                previous_token: None,
            },
        );
        assert_wire(
            r#"{"code":"654321","device_name":"Phone","previous_token":"old"}"#,
            &PairRequest {
                code: "654321".to_owned(),
                device_name: "Phone".to_owned(),
                host_id: None,
                previous_token: Some(Secret::new("old")),
            },
        );
        assert_wire(
            r#"{"host_id":"mac","host_name":"Mac","device_id":"d-1","token":"t"}"#,
            &PairResponse {
                host_id: HostId::new("mac"),
                host_name: "Mac".to_owned(),
                device_id: DeviceId::new("d-1"),
                token: Secret::new("t"),
            },
        );
        assert_wire(
            r#"{"remote_vibe_id":7,"path":"Dubs","slug":"dubs","created_at":1}"#,
            &CatalogVibe {
                remote_vibe_id: RemoteVibeId(7),
                path: "Dubs".to_owned(),
                slug: "dubs".to_owned(),
                created_at: 1,
            },
        );
        assert_wire(
            r#"{"sent_at":9,"ops":[{"op_id":"op-1","created_at":8,"op":{"kind":"vibe_assign","remote_track_id":42,"vibe_slug":"dubs","vibe_id":7}},{"op_id":"op-2","created_at":8,"op":{"kind":"vibe_delete","slug":"dubs"}}]}"#,
            &OpsBatchRequest {
                sent_at: 9,
                ops: vec![
                    CompanionOpEnvelope {
                        op_id: OpId::new("op-1"),
                        created_at: 8,
                        op: CompanionOp::VibeAssign {
                            remote_track_id: RemoteTrackId(42),
                            vibe_slug: "dubs".to_owned(),
                            vibe_id: Some(RemoteVibeId(7)),
                        },
                    },
                    CompanionOpEnvelope {
                        op_id: OpId::new("op-2"),
                        created_at: 8,
                        op: CompanionOp::VibeDelete {
                            slug: "dubs".to_owned(),
                            vibe_id: None,
                        },
                    },
                ],
                catalog_epoch: None,
                last_rev: None,
            },
        );
        // An ID is never checked, so an odd one from another version gets through.
        assert_wire(
            r#"{"applied":["op-1",""],"skipped":[{"op_id":"op 2/é","reason":"gone"}],"server_rev":3}"#,
            &OpsBatchResponse {
                applied: vec![OpId::new("op-1"), OpId::new("")],
                skipped: vec![SkippedOp {
                    op_id: OpId::new("op 2/é"),
                    reason: "gone".to_owned(),
                }],
                server_rev: 3,
            },
        );
    }

    /// The host's catalog names tracks by its own IDs, as plain numbers.
    #[test]
    fn a_catalog_track_keeps_its_wire_form() {
        let json = r#"{"protocol_version":1,"host_id":"mac","server_rev":5,"catalog_epoch":"e","unchanged":false,"vibes":[],"tracks":[{"remote_track_id":42,"file_name":"a.flac","file_size":1,"modified_at":2,"audio_hash":null,"properties":PROPS,"tags":TAGS,"key_bpm":[],"grid_review":null,"vibe_slugs":["dubs"],"quality":null,"loudness":null,"field_overrides":[],"waveform_at":null,"music_map_at":null,"added_at":3,"missing_since":null}]}"#
            .replace("PROPS", &serde_json::to_string(&AudioProperties::default()).expect("json"))
            .replace("TAGS", &serde_json::to_string(&TrackTags::default()).expect("json"));
        let catalog: CatalogResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(catalog.host_id, HostId::new("mac"));
        assert_eq!(catalog.tracks[0].remote_track_id, RemoteTrackId(42));
        assert_eq!(serde_json::to_string(&catalog).expect("json"), json);
    }
}
