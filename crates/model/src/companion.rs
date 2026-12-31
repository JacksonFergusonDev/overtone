//! Identifiers used between a companion or mirror and the host it syncs with.

use std::fmt;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A host's own ID for one of its tracks, as a phone or mirror knows it.
///
/// The same track has a different `TrackId` in every
/// library, so the two are never interchangeable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(transparent)]
pub struct RemoteTrackId(pub i64);

impl fmt::Display for RemoteTrackId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A host's own ID for one of its Vibes, which a rename there does not change.
///
/// Never interchangeable with a local `VibeId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(transparent)]
pub struct RemoteVibeId(pub i64);

/// Defines an opaque text identifier. Any text is accepted, because IDs come
/// from other devices and from databases written by older versions.
macro_rules! text_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(id: impl Into<String>) -> Self {
                Self(id.into())
            }

            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

text_id! {
    /// The persistent ID a companion host (a desktop or home server) picked for
    /// itself.
    #[derive(TS)]
    #[ts(export)]
    HostId
}

text_id! {
    /// The ID a host gave a device when it paired.
    #[derive(TS)]
    #[ts(export)]
    DeviceId
}

text_id! {
    /// The ID of one queued edit, by which a host recognizes an edit that is
    /// sent twice.
    OpId
}

named_enum! {
    /// What a queued edit does, as `CompanionOp` tags it.
    CompanionOpKind {
        VibeCreate => "vibe_create",
        VibeRename => "vibe_rename",
        VibeDelete => "vibe_delete",
        VibeAssign => "vibe_assign",
        VibeUnassign => "vibe_unassign",
        SetReview => "set_review",
        SetFieldOverride => "set_field_override",
        ClearFieldOverride => "clear_field_override",
    }
}
