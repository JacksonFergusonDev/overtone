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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CollectionFolder {
    pub relative: String,
    pub label: String,
    pub direct: u32,
    pub total: u32,
    pub action: FolderAction,
    pub destination: Option<VibePath>,
    pub existing: Option<VibeId>,
    pub also: Option<VibeId>,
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
    pub new_tracks: u32,
    pub assignments: u32,
    pub index_only: u32,
    pub skipped: u32,
    pub previously_present: Vec<String>,
    pub collisions: Vec<VibePath>,
    pub issues: Vec<String>,
    pub unreadable: Vec<ScanFailure>,
    pub blocked_paths: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CollectionImportResult {
    pub indexed: u32,
    pub assigned: u32,
    pub saved_rules: bool,
    pub backup: Option<String>,
}
