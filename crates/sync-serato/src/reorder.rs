//! Telling an order the DJ made in Serato from one Overtone has to write.
//!
//! This runs before any block crate is planned, so that a crate holding a new
//! order is left alone whoever wants its name by now.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use ts_rs::TS;

use crate::SeratoError;
use crate::codec::CrateFile;
use crate::names::{SUBCRATE_SEPARATOR, name_key, parse_crate_filename};
use crate::paths::path_key;
use crate::plan::{Existing, FileAction, SeratoFilePlan, plan_file};

/// A block's crate: what was last written to it, so that an order changed in
/// Serato can be told apart from one changed in Overtone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockCrate {
    /// As in the block's [`crate::DesiredCrate`].
    pub segments: Vec<String>,
    pub block_id: i64,
    /// The block's own name, which the crate's may have had to change.
    pub name: String,
    /// All the block's tracks in order, including any whose file is missing.
    pub tracks: Vec<PathBuf>,
    /// `None` if this library has no record of writing it.
    pub written: Option<WrittenCrate>,
    /// Whether the block can take over Serato's order. Not when it repeats a
    /// track, since a crate lists each one once.
    pub can_take: bool,
    pub keep: KeepOvertone,
}

/// Which orders made in Serato the DJ chose to write Overtone's over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum KeepOvertone {
    /// None yet.
    #[default]
    No,
    /// Whatever Serato has.
    Any,
    /// Only this order, the one the DJ was shown.
    Seen(Vec<PathBuf>),
}

/// A crate file and the `ptrk` strings written to it, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenCrate {
    pub filename: String,
    pub tracks: Vec<String>,
}

/// A block's crate whose tracks were put in another order in Serato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct SeratoReorder {
    pub block_id: i64,
    /// The block's name.
    pub name: String,
    /// The crate file that has the new order.
    pub filename: String,
    /// The crate's tracks that the block still has, including any whose file
    /// is missing, in Serato's order.
    pub tracks: Vec<PathBuf>,
    /// Whether Overtone's track list changed too since the last sync.
    pub block_changed: bool,
    /// Whether this plan writes Overtone's order over it. If not, the crate
    /// is left as it is.
    pub keep_overtone: bool,
    /// The crate's `ptrk` strings in Serato's order.
    #[serde(skip)]
    #[ts(skip)]
    pub ptrks: Vec<String>,
}

/// What the orders made in Serato keep a plan from writing. Crates are
/// identified by [`name_key`].
#[derive(Default)]
pub(crate) struct Reorders {
    pub(crate) found: Vec<SeratoReorder>,
    /// Crates left as they are until the DJ chooses an order.
    pub(crate) held: BTreeMap<String, SeratoFilePlan>,
    /// Blocks waiting for that choice, whose own crates aren't written.
    pub(crate) waiting: HashSet<String>,
    /// Old crates of renamed blocks that can't be read.
    pub(crate) damaged: HashSet<String>,
    /// Blocks with such a crate. Their record stays, so the crate does too.
    pub(crate) unrecorded: HashSet<String>,
    pub(crate) warnings: Vec<String>,
}

/// A block crate being planned: its name key, its block, and the `ptrk`
/// strings of the present tracks it is to hold.
pub(crate) type PlannedBlock<'a> = (String, &'a BlockCrate, &'a [String]);

/// `ptrk` gives a track's string in this folder, or `None` if it lives on
/// another volume.
pub(crate) fn find(
    dir: &Path,
    existing: &HashMap<String, Existing>,
    blocks: &[PlannedBlock<'_>],
    ptrk: impl Fn(&Path) -> Option<String>,
) -> Result<Reorders, SeratoError> {
    let mut reorders = Reorders::default();
    for (key, block, present) in blocks {
        let Some(last) = block.written.as_ref().filter(|_| block.can_take) else {
            continue;
        };
        // The file last written, which a rename leaves behind.
        let Some(old_key) = parse_crate_filename(&last.filename)
            .map(|segments| name_key(&segments.join(SUBCRATE_SEPARATOR)))
        else {
            continue;
        };
        let Some(entry) = existing.get(&old_key) else {
            continue;
        };
        let bytes = std::fs::read(dir.join(&entry.filename))?;
        let order = match CrateFile::parse(&bytes).and_then(|file| file.track_paths()) {
            Ok(order) => order,
            // Planning the crate itself reports it.
            Err(_) if old_key == *key => continue,
            Err(err) => {
                reorders.warnings.push(format!(
                    "{} was left as it is because it can't be read: {err}",
                    entry.filename
                ));
                reorders.damaged.insert(old_key);
                reorders.unrecorded.insert(key.clone());
                continue;
            }
        };
        let all: Vec<(String, &PathBuf)> = block
            .tracks
            .iter()
            .filter_map(|path| Some((ptrk(path)?, path)))
            .collect();
        let order_keys = keys(&order);
        let last_keys = keys(&last.tracks);
        if order_keys == last_keys || sorted(&order_keys) != sorted(&last_keys) {
            continue;
        }
        let all_ptrks: Vec<String> = all.iter().map(|(ptrk, _)| ptrk.clone()).collect();
        if !moves(&entry.filename, &bytes, &all_ptrks)? {
            continue;
        }
        let by_key: HashMap<String, &PathBuf> = all
            .iter()
            .map(|(ptrk, path)| (path_key(ptrk), *path))
            .collect();
        let tracks: Vec<PathBuf> = order_keys
            .iter()
            .filter_map(|key| by_key.get(key).map(|&path| path.clone()))
            .collect();
        // A file gone missing is still in the block.
        let mut still: Vec<String> = keys(&all_ptrks);
        still.retain(|key| last_keys.contains(key));
        let added = keys(present).iter().any(|key| !last_keys.contains(key));
        let keep_overtone = match &block.keep {
            KeepOvertone::No => false,
            KeepOvertone::Any => true,
            KeepOvertone::Seen(seen) => *seen == tracks,
        };
        reorders.found.push(SeratoReorder {
            block_id: block.block_id,
            name: block.name.clone(),
            filename: entry.filename.clone(),
            tracks,
            block_changed: added || still != last_keys,
            keep_overtone,
            ptrks: order,
        });
        if !keep_overtone {
            reorders.waiting.insert(key.clone());
            reorders.held.insert(
                old_key,
                SeratoFilePlan {
                    filename: entry.filename.clone(),
                    action: FileAction::Held,
                    track_count: order_keys.len(),
                    original: Some(bytes),
                    new_bytes: None,
                },
            );
        }
    }
    Ok(reorders)
}

fn keys(ptrks: &[String]) -> Vec<String> {
    ptrks.iter().map(|ptrk| path_key(ptrk)).collect()
}

fn sorted(list: &[String]) -> Vec<&String> {
    let mut list: Vec<&String> = list.iter().collect();
    list.sort();
    list
}

/// Whether putting the crate in the block's order would move any of its tracks.
fn moves(filename: &str, on_disk: &[u8], block: &[String]) -> Result<bool, SeratoError> {
    let planned = plan_file(
        filename.to_owned(),
        Some(block),
        true,
        Some(on_disk.to_vec()),
    )?;
    Ok(matches!(
        planned.action,
        FileAction::Update {
            reordered: true,
            ..
        }
    ))
}
