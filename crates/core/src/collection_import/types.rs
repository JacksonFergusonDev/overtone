use std::collections::BTreeMap;

use overtone_model::{VibeId, VibePath};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::scan::ScanFailure;

/// The user's explicit rule at one source folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum FolderAction {
    /// The folder's literal name, or a user-entered replacement, becomes a vibe.
    Vibe {
        name: Option<String>,
    },
    /// Direct tracks go into the existing vibe and children start below it.
    Existing {
        vibe_id: VibeId,
    },
    Flatten {
        assign_direct: bool,
    },
    IndexOnly,
    Skip,
}

/// A folder's primary mapping and an optional second assignment for its branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FolderRule {
    pub action: FolderAction,
    pub also: Option<VibeId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CollectionRules {
    pub mirror: bool,
    pub folders: BTreeMap<String, FolderRule>,
    pub combine: Vec<VibePath>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum LabelMatchKind {
    SameName,
    GenreAlias,
    PossibleTypo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CollectionLabelMatch {
    pub label: String,
    pub target: Option<VibeId>,
    pub kind: LabelMatchKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CollectionFolderHint {
    NumberedDiscs,
    SameAlbum,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CollectionFolder {
    pub relative: String,
    pub label: String,
    pub issue: Option<String>,
    pub direct: usize,
    pub total: usize,
    pub action: FolderAction,
    pub destination: Option<VibePath>,
    pub existing: Option<VibeId>,
    pub also: Option<VibeId>,
    pub label_matches: Vec<CollectionLabelMatch>,
    pub index_only_hint: Option<CollectionFolderHint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CollectionPattern {
    pub labels: Vec<String>,
    pub matches: Vec<Vec<String>>,
    pub partial: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CollectionPreview {
    pub root: String,
    pub folders: Vec<CollectionFolder>,
    pub patterns: Vec<CollectionPattern>,
    pub rules: CollectionRules,
    pub previously_imported: bool,
    pub new_tracks: usize,
    pub assignments: usize,
    pub index_only: usize,
    pub skipped: usize,
    pub previously_present: Vec<String>,
    pub collisions: Vec<VibePath>,
    pub issues: Vec<String>,
    pub unreadable: Vec<ScanFailure>,
    pub blocked_paths: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CollectionImportResult {
    pub indexed: usize,
    pub assigned: usize,
    pub saved_rules: bool,
    pub backup: Option<String>,
    pub warnings: Vec<ScanFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum CollectionSource {
    Folder {
        path: String,
        rules: Option<CollectionRules>,
    },
    Serato {
        path: String,
        rules: Option<PlaylistRules>,
    },
    Rekordbox {
        path: String,
        rules: Option<PlaylistRules>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlaylistRules {
    pub groups: BTreeMap<String, PlaylistAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum PlaylistAction {
    Ignore,
    IndexOnly,
    Folder { root: String, relative: String },
    Existing { vibe_id: VibeId },
    New { path: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PlaylistMatchBasis {
    Name,
    GenreAlias,
    Tracks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PlaylistMatch {
    pub basis: PlaylistMatchBasis,
    pub root: String,
    pub relative: String,
    pub destination: VibePath,
    pub shared: usize,
    pub folder_tracks: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PlaylistGroup {
    pub key: String,
    pub label: String,
    pub suggested_path: String,
    pub skipped: usize,
    pub can_create: bool,
    pub tracks: usize,
    pub unavailable: Vec<ScanFailure>,
    pub destination: Option<VibePath>,
    pub suggestion: Option<PlaylistMatch>,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PlaylistPreview {
    pub groups: Vec<PlaylistGroup>,
    pub issues: Vec<String>,
    pub notices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CollectionBatchPreview {
    pub sources: Vec<CollectionSource>,
    pub folders: Vec<CollectionPreview>,
    pub playlists: Vec<Option<PlaylistPreview>>,
    pub folder_collisions: Vec<VibePath>,
    pub combine_folders: Vec<VibePath>,
    pub new_tracks: usize,
    pub assignments: usize,
    pub index_only: usize,
}
