//! Persistence for desktop-to-mobile companion sync: paired hosts, paired
//! devices, remote track mappings + local audio cache state, offline vibe
//! pins, mobile mutation outbox, and desktop op deduplication.

mod client;
mod server;

use std::path::PathBuf;

use overtone_model::{
    CompanionOpKind, DeviceId, HostId, MaybeKnown, OpId, RemoteTrackId, Secret, SetSheet, TrackId,
    UnixMillis,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{Library, LibraryError, SteadyTime};

pub use client::CompanionClientRepo;
pub use server::CompanionServerRepo;

/// Preferred audio transfer quality for companion downloads and streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CompanionAudioQuality {
    Original,
    Opus160,
    Opus128,
    Aac256,
    Aac192,
}

impl CompanionAudioQuality {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Opus160 => "opus160",
            Self::Opus128 => "opus128",
            Self::Aac256 => "aac256",
            Self::Aac192 => "aac192",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, LibraryError> {
        match raw {
            "original" => Ok(Self::Original),
            "opus160" => Ok(Self::Opus160),
            "opus128" => Ok(Self::Opus128),
            "aac256" => Ok(Self::Aac256),
            "aac192" => Ok(Self::Aac192),
            other => Err(LibraryError::Corrupt {
                column: "companion_hosts.audio_quality",
                value: other.to_string(),
            }),
        }
    }
}

/// A desktop host paired with this mobile device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionHost {
    pub host_id: HostId,
    pub name: String,
    pub base_url: String,
    #[serde(skip_serializing)]
    #[ts(skip)]
    pub token: Secret,
    pub last_rev: u64,
    pub last_synced_at: Option<UnixMillis>,
    pub audio_quality: CompanionAudioQuality,
    pub cache_limit_mb: u64,
    pub created_at: UnixMillis,
}

/// A mobile device paired with this desktop host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionDevice {
    pub device_id: DeviceId,
    pub name: String,
    pub created_at: UnixMillis,
    pub last_seen_at: Option<UnixMillis>,
    pub revoked_at: Option<UnixMillis>,
}

/// Mapping from a local mobile `TrackId` to its desktop source track and
/// optional local audio cache file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionTrack {
    pub track_id: TrackId,
    pub host_id: HostId,
    pub remote_track_id: RemoteTrackId,
    pub remote_audio_hash: Option<String>,
    pub cache_path: Option<PathBuf>,
    pub cache_quality: Option<CompanionAudioQuality>,
    pub cache_bytes: u64,
    pub last_played_at: Option<UnixMillis>,
    /// When the desktop computed the waveform last seen in its catalog.
    pub remote_waveform_at: Option<UnixMillis>,
    /// When the desktop made the track map last seen in its catalog.
    pub remote_music_map_at: Option<UnixMillis>,
    /// The `remote_music_map_at` of the map this phone last fetched.
    pub music_map_fetched_at: Option<UnixMillis>,
}

/// A Vibe slug pinned for offline download on mobile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionPinnedVibe {
    pub host_id: HostId,
    pub vibe_slug: String,
    pub pinned_at: UnixMillis,
}

/// The planned sets of a paired desktop, as of the last sync that brought them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionSetSheets {
    pub host_id: HostId,
    pub host_name: String,
    pub synced_at: UnixMillis,
    pub sheets: Vec<SetSheet>,
}

/// A queued mobile mutation waiting to be pushed to the paired desktop host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionOutboxEntry {
    pub seq: i64,
    pub op_id: OpId,
    pub host_id: HostId,
    pub kind: MaybeKnown<CompanionOpKind>,
    pub payload: String,
    pub created_at: UnixMillis,
    /// The same moment on the steady clock, if the device has one.
    #[serde(skip)]
    pub queued_at: Option<SteadyTime>,
}

/// An edit this device made that a host turned down, kept for 30 days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionRejectedOp {
    pub id: i64,
    pub host_id: HostId,
    pub kind: MaybeKnown<CompanionOpKind>,
    /// The edit, as JSON.
    pub payload: String,
    /// Why the host did not apply it.
    pub reason: String,
    pub created_at: UnixMillis,
    pub rejected_at: UnixMillis,
}

impl Library {
    /// Returns a borrowed repository view for desktop/home-server companion
    /// persistence (catalog revisions, pairing, paired devices, applied ops).
    pub fn companion_server(&self) -> CompanionServerRepo<'_> {
        CompanionServerRepo::new(self)
    }

    /// Returns a borrowed repository view for mobile/client companion
    /// persistence (paired hosts, remote tracks, audio cache, pins, outbox).
    pub fn companion_client(&self) -> CompanionClientRepo<'_> {
        CompanionClientRepo::new(self)
    }
}

#[cfg(test)]
mod tests;
