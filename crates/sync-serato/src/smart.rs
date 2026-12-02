//! Read-only access to Serato smart crates (`_Serato_/SmartCrates/*.scrate`).
//!
//! A smart crate uses the same TLV container as a `.crate`, with a different
//! version string and three more container tags: `rart` and `rlut` each hold
//! one `brut` boolean (match all rules, update live), and every `rurt` is one
//! rule holding a comparison (`trft`), a field number (`urkt`), and a value in
//! `trpt` (text), `trtt` (date text), or `urpt` (a big-endian u32). After the
//! rules come the same `osrt`, `ovct`, and `otrk` records as a regular crate:
//! the sort, the columns, and the tracks the rules matched when Serato last
//! saved the file.
//!
//! The field numbers and comparison codes come from the format knowledge in
//! bvandercar-vt/serato-tools (MIT, see `THIRD-PARTY-NOTICES.md`). Nothing
//! here writes: Overtone never creates, edits, or deletes a smart crate. The
//! parsed [`SmartCrate::file`] keeps every record, known or not, so a parse
//! followed by a serialize returns the original bytes.

use std::path::Path;

use serde::Serialize;
use ts_rs::TS;

use crate::SeratoError;
use crate::codec::{
    Column, Content, CrateFile, Record, SortOrder, TAG_COLUMN, TAG_SORT, TAG_TRACK, Tag,
};
use crate::names::{SUBCRATE_SEPARATOR, name_key};

/// Folder inside `_Serato_` holding the smart crates.
pub const SMART_CRATES_DIR: &str = "SmartCrates";

/// Extension of smart crate files.
pub const SMART_CRATE_EXTENSION: &str = ".scrate";

/// Nesting delimiter in smart crate file names. Regular crates use `%%`.
pub const SMART_SUBCRATE_SEPARATOR: &str = "\u{226b}\u{226b}";

/// Version string Serato writes into smart crates.
pub const SMART_CRATE_VERSION: &str = "1.0/Serato ScratchLive Smart Crate";

const TAG_RULE: Tag = *b"rurt";
const TAG_MATCH_ALL: Tag = *b"rart";
const TAG_LIVE_UPDATE: Tag = *b"rlut";
const TAG_SETTING: Tag = *b"brut";
const TAG_COMPARISON: Tag = *b"trft";
const TAG_FIELD: Tag = *b"urkt";
const TAG_VALUE_TEXT: Tag = *b"trpt";
const TAG_VALUE_DATE: Tag = *b"trtt";
const TAG_VALUE_INTEGER: Tag = *b"urpt";

/// Tags whose payload is a list of nested records in a smart crate.
const SMART_CONTAINER_TAGS: [Tag; 6] = [
    TAG_SORT,
    TAG_COLUMN,
    TAG_TRACK,
    TAG_RULE,
    TAG_MATCH_ALL,
    TAG_LIVE_UPDATE,
];

/// The track field a rule tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export, rename = "SeratoSmartField")]
#[serde(tag = "kind", content = "code", rename_all = "snake_case")]
pub enum SmartField {
    Added,
    Album,
    Artist,
    Bpm,
    Comment,
    Composer,
    Filename,
    Genre,
    Grouping,
    Key,
    Label,
    Plays,
    Remixer,
    Song,
    Year,
    /// A field number this version doesn't know, such as one a newer Serato
    /// wrote.
    Unknown(u32),
}

impl SmartField {
    pub fn from_code(code: u32) -> Self {
        match code {
            25 => Self::Added,
            8 => Self::Album,
            7 => Self::Artist,
            15 => Self::Bpm,
            17 => Self::Comment,
            22 => Self::Composer,
            4 => Self::Filename,
            9 => Self::Genre,
            19 => Self::Grouping,
            51 => Self::Key,
            21 => Self::Label,
            79 => Self::Plays,
            20 => Self::Remixer,
            6 => Self::Song,
            23 => Self::Year,
            other => Self::Unknown(other),
        }
    }

    pub fn code(self) -> u32 {
        match self {
            Self::Added => 25,
            Self::Album => 8,
            Self::Artist => 7,
            Self::Bpm => 15,
            Self::Comment => 17,
            Self::Composer => 22,
            Self::Filename => 4,
            Self::Genre => 9,
            Self::Grouping => 19,
            Self::Key => 51,
            Self::Label => 21,
            Self::Plays => 79,
            Self::Remixer => 20,
            Self::Song => 6,
            Self::Year => 23,
            Self::Unknown(code) => code,
        }
    }

    /// The name Serato shows for the field, in lowercase.
    pub fn name(self) -> String {
        match self {
            Self::Added => "added",
            Self::Album => "album",
            Self::Artist => "artist",
            Self::Bpm => "bpm",
            Self::Comment => "comment",
            Self::Composer => "composer",
            Self::Filename => "filename",
            Self::Genre => "genre",
            Self::Grouping => "grouping",
            Self::Key => "key",
            Self::Label => "label",
            Self::Plays => "plays",
            Self::Remixer => "remixer",
            Self::Song => "song",
            Self::Year => "year",
            Self::Unknown(code) => return format!("field {code}"),
        }
        .to_owned()
    }
}

/// How a rule compares its value with a track's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export, rename = "SeratoSmartComparison")]
#[serde(tag = "kind", content = "code", rename_all = "snake_case")]
pub enum SmartComparison {
    /// `cond_con_str`
    Contains,
    /// `cond_dnc_str`
    DoesNotContain,
    /// `cond_is_str`
    Is,
    /// `cond_isn_str`
    IsNot,
    /// `cond_bef_str`
    DateBeforeText,
    /// `cond_aft_str`
    DateAfterText,
    /// `cond_bef_time`
    Before,
    /// `cond_aft_time`
    After,
    /// `cond_greq_uint`
    AtLeast,
    /// `cond_lseq_uint`
    AtMost,
    /// A code this version doesn't know.
    Unknown(String),
}

impl SmartComparison {
    pub fn from_code(code: &str) -> Self {
        match code {
            "cond_con_str" => Self::Contains,
            "cond_dnc_str" => Self::DoesNotContain,
            "cond_is_str" => Self::Is,
            "cond_isn_str" => Self::IsNot,
            "cond_bef_str" => Self::DateBeforeText,
            "cond_aft_str" => Self::DateAfterText,
            "cond_bef_time" => Self::Before,
            "cond_aft_time" => Self::After,
            "cond_greq_uint" => Self::AtLeast,
            "cond_lseq_uint" => Self::AtMost,
            other => Self::Unknown(other.to_owned()),
        }
    }

    /// Words for the comparison, as in `artist contains "Aphex"`.
    pub fn words(&self) -> &str {
        match self {
            Self::Contains => "contains",
            Self::DoesNotContain => "does not contain",
            Self::Is => "is",
            Self::IsNot => "is not",
            Self::DateBeforeText | Self::Before => "is before",
            Self::DateAfterText | Self::After => "is after",
            Self::AtLeast => "is at least",
            Self::AtMost => "is at most",
            Self::Unknown(code) => code,
        }
    }
}

/// The value a rule compares with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export, rename = "SeratoSmartValue")]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum SmartValue {
    Text(String),
    /// A date as Serato writes it, such as `5/13/2020`.
    Date(String),
    Integer(u32),
}

impl SmartValue {
    fn display(&self) -> String {
        match self {
            Self::Text(text) => format!("{text:?}"),
            Self::Date(date) => date.clone(),
            Self::Integer(number) => number.to_string(),
        }
    }
}

/// One rule of a smart crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export, rename = "SeratoSmartRule")]
pub struct SmartRule {
    pub field: SmartField,
    pub comparison: SmartComparison,
    pub value: Option<SmartValue>,
}

impl SmartRule {
    /// The rule in words, such as `bpm is at least 120`.
    pub fn describe(&self) -> String {
        let mut text = format!("{} {}", self.field.name(), self.comparison.words());
        if let Some(value) = &self.value {
            text.push(' ');
            text.push_str(&value.display());
        }
        text
    }
}

/// A parsed smart crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmartCrate {
    /// Every record, in file order, for lossless serialization.
    pub file: CrateFile,
    pub version: Option<String>,
    /// `rart`: whether a track must match every rule (`true`) or any rule.
    /// `None` when the file has no such record.
    pub match_all: Option<bool>,
    /// `rlut`: whether Serato refreshes the crate as the library changes.
    pub live_update: Option<bool>,
    pub rules: Vec<SmartRule>,
    pub sort: Option<SortOrder>,
    pub columns: Vec<Column>,
    /// `ptrk` paths of the tracks the rules matched when Serato last saved,
    /// exactly as stored (volume-relative, no leading slash).
    pub track_paths: Vec<String>,
    /// Records that couldn't be read, such as a rule without a field number.
    pub issues: Vec<String>,
}

impl SmartCrate {
    /// Parses a `.scrate` file. Structural damage (a length that overruns its
    /// container) is an error. A rule or setting that can't be decoded is
    /// listed in [`SmartCrate::issues`] and the rest is still read.
    pub fn parse(bytes: &[u8]) -> Result<Self, SeratoError> {
        let file = CrateFile::parse_with_containers(bytes, &SMART_CONTAINER_TAGS)?;
        let mut issues = Vec::new();
        let version = match file.version() {
            Ok(version) => version,
            Err(err) => {
                issues.push(format!("version: {err}"));
                None
            }
        };
        let match_all = setting(&file, TAG_MATCH_ALL, "match all", &mut issues);
        let live_update = setting(&file, TAG_LIVE_UPDATE, "live update", &mut issues);
        let mut rules = Vec::new();
        for record in file.records.iter().filter(|r| r.tag == TAG_RULE) {
            match read_rule(record) {
                Ok(rule) => rules.push(rule),
                Err(why) => issues.push(format!("rule: {why}")),
            }
        }
        let sort = file.sort_order().unwrap_or_else(|err| {
            issues.push(format!("sort order: {err}"));
            None
        });
        let columns = file.columns().unwrap_or_else(|err| {
            issues.push(format!("columns: {err}"));
            Vec::new()
        });
        let mut track_paths = Vec::new();
        for record in file.track_records() {
            match record.track_path() {
                Ok(Some(path)) => track_paths.push(path),
                Ok(None) => {}
                Err(err) => issues.push(format!("track: {err}")),
            }
        }
        Ok(Self {
            file,
            version,
            match_all,
            live_update,
            rules,
            sort,
            columns,
            track_paths,
            issues,
        })
    }
}

fn setting(file: &CrateFile, tag: Tag, label: &str, issues: &mut Vec<String>) -> Option<bool> {
    let record = file.records.iter().find(|r| r.tag == tag)?;
    match record.child(TAG_SETTING).map(|r| &r.content) {
        Some(Content::Data(bytes)) if !bytes.is_empty() => Some(bytes[0] != 0),
        _ => {
            issues.push(format!("{label} setting has no value"));
            None
        }
    }
}

fn read_rule(record: &Record) -> Result<SmartRule, String> {
    let comparison = record
        .child(TAG_COMPARISON)
        .ok_or("no comparison")?
        .as_text()
        .map_err(|err| format!("comparison: {err}"))?;
    let field = match record.child(TAG_FIELD).map(|r| &r.content) {
        Some(Content::Data(bytes)) => {
            u32_from(bytes).ok_or_else(|| format!("field number has {} bytes", bytes.len()))?
        }
        _ => return Err("no field number".to_owned()),
    };
    let value = read_value(record)?;
    Ok(SmartRule {
        field: SmartField::from_code(field),
        comparison: SmartComparison::from_code(&comparison),
        value,
    })
}

fn read_value(record: &Record) -> Result<Option<SmartValue>, String> {
    if let Some(text) = record.child(TAG_VALUE_TEXT) {
        return text
            .as_text()
            .map(|t| Some(SmartValue::Text(t)))
            .map_err(|err| format!("text value: {err}"));
    }
    if let Some(date) = record.child(TAG_VALUE_DATE) {
        return date
            .as_text()
            .map(|t| Some(SmartValue::Date(t)))
            .map_err(|err| format!("date value: {err}"));
    }
    match record.child(TAG_VALUE_INTEGER).map(|r| &r.content) {
        Some(Content::Data(bytes)) => u32_from(bytes)
            .map(|n| Some(SmartValue::Integer(n)))
            .ok_or_else(|| format!("integer value has {} bytes", bytes.len())),
        _ => Ok(None),
    }
}

fn u32_from(bytes: &[u8]) -> Option<u32> {
    <[u8; 4]>::try_from(bytes).ok().map(u32::from_be_bytes)
}

/// Segments of a smart crate name, split on either separator.
pub fn smart_crate_segments(name: &str) -> Vec<String> {
    name.replace(SMART_SUBCRATE_SEPARATOR, SUBCRATE_SEPARATOR)
        .split(SUBCRATE_SEPARATOR)
        .map(str::to_owned)
        .collect()
}

/// A smart crate file found in `SmartCrates`, read or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export, rename = "SeratoSmartCrateSummary")]
pub struct SmartCrateSummary {
    /// File name inside `SmartCrates`.
    pub filename: String,
    /// Crate name as Serato shows it, with `/` between parent and child.
    pub name: String,
    /// Key that a regular crate's [`name_key`] collides with. Not for display.
    #[serde(skip)]
    #[ts(skip)]
    pub key: String,
    pub rules: Vec<SmartRule>,
    pub match_all: Option<bool>,
    pub live_update: Option<bool>,
    /// Tracks the rules matched when Serato last saved the file.
    pub track_count: usize,
    /// Parts of the file that couldn't be read. A file that couldn't be
    /// parsed at all has one entry and no rules.
    pub issues: Vec<String>,
}

impl SmartCrateSummary {
    /// Whether the rules were read without problems.
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }
}

fn summarize(filename: &str, bytes: &[u8]) -> SmartCrateSummary {
    let stem = filename
        .strip_suffix(SMART_CRATE_EXTENSION)
        .unwrap_or(filename);
    let segments = smart_crate_segments(stem);
    let key = name_key(&segments.join(SUBCRATE_SEPARATOR));
    let name = segments.join("/");
    match SmartCrate::parse(bytes) {
        Ok(parsed) => SmartCrateSummary {
            filename: filename.to_owned(),
            name,
            key,
            track_count: parsed.track_paths.len(),
            match_all: parsed.match_all,
            live_update: parsed.live_update,
            rules: parsed.rules,
            issues: parsed.issues,
        },
        Err(err) => SmartCrateSummary {
            filename: filename.to_owned(),
            name,
            key,
            rules: Vec::new(),
            match_all: None,
            live_update: None,
            track_count: 0,
            issues: vec![err.to_string()],
        },
    }
}

/// Reads every `*.scrate` file in `<serato_dir>/SmartCrates`, sorted by file
/// name. A missing folder gives an empty list. A file that can't be read or
/// parsed still appears, with its problem in
/// [`SmartCrateSummary::issues`], because its name still counts.
pub fn read_smart_crates(serato_dir: &Path) -> Result<Vec<SmartCrateSummary>, SeratoError> {
    let dir = serato_dir.join(SMART_CRATES_DIR);
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(filename) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if filename.starts_with('.') || !filename.ends_with(SMART_CRATE_EXTENSION) {
            continue;
        }
        if !entry.file_type()?.is_file() {
            continue;
        }
        found.push(match std::fs::read(entry.path()) {
            Ok(bytes) => summarize(&filename, &bytes),
            Err(err) => {
                let mut summary = summarize(&filename, &[]);
                summary.issues = vec![format!("couldn't read the file: {err}")];
                summary
            }
        });
    }
    found.sort_by(|a, b| a.filename.cmp(&b.filename));
    Ok(found)
}

#[cfg(test)]
#[path = "smart_tests.rs"]
mod tests;
