use clap::Subcommand;
use overtone_core::CoreError;
use overtone_core::library::{Library, LibraryError};
use overtone_core::model::{Block, BlockTrack};

use super::resolve_tracks;
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub enum BlockCommand {
    /// List blocks with their tracks in order.
    Ls,
    /// Create a block from tracks (ids or paths) in the order given.
    Create {
        name: String,
        #[arg(required = true)]
        tracks: Vec<String>,
    },
    /// Replace a block's tracks (ids or paths), to reorder, add, or remove.
    Set {
        name: String,
        #[arg(required = true)]
        tracks: Vec<String>,
    },
    /// Rename a block.
    Rename { name: String, new_name: String },
    /// Delete a block. Its tracks and saved transitions stay.
    Delete { name: String },
}

/// Finds a block by name, ignoring case as block names do.
pub(super) fn find(library: &Library, name: &str) -> Result<Block, CoreError> {
    let wanted = overtone_core::model::block_name(name).map_err(LibraryError::from)?;
    library
        .blocks()?
        .into_iter()
        .find(|block| {
            overtone_core::model::block_name(&block.name)
                .is_ok_and(|name| name.slug() == wanted.slug())
        })
        .ok_or_else(|| {
            CoreError::Library(LibraryError::NotFoundByName {
                kind: "block",
                name: name.to_owned(),
            })
        })
}

pub fn run(library: &Library, command: &BlockCommand, out: &Output) -> Result<(), CoreError> {
    match command {
        BlockCommand::Ls => list(library, out)?,
        BlockCommand::Create { name, tracks } => {
            let block = library.transaction(|library| {
                let ids = resolve_tracks(library, tracks)?;
                Ok::<_, CoreError>(library.create_block(name, &ids)?)
            })?;
            out.emit(&block, || {
                println!("Block {} ({} tracks)", block.name, block.tracks.len());
            });
        }
        BlockCommand::Set { name, tracks } => {
            let block = library.transaction(|library| {
                let block = find(library, name)?;
                let tracks: Vec<BlockTrack> = resolve_tracks(library, tracks)?
                    .into_iter()
                    .map(|track_id| BlockTrack {
                        track_id,
                        // Keep the choice: the library drops one that no
                        // longer leads into the next track.
                        transition_id: block
                            .tracks
                            .iter()
                            .find(|old| old.track_id == track_id)
                            .and_then(|old| old.transition_id),
                    })
                    .collect();
                Ok::<_, CoreError>(library.set_block_tracks(block.id, &tracks)?)
            })?;
            out.emit(&block, || {
                println!("Block {} ({} tracks)", block.name, block.tracks.len());
            });
        }
        BlockCommand::Rename { name, new_name } => {
            let block = library.transaction(|library| {
                let block = find(library, name)?;
                Ok::<_, CoreError>(library.rename_block(block.id, new_name)?)
            })?;
            out.emit(&block, || println!("Renamed {name} to {}", block.name));
        }
        BlockCommand::Delete { name } => {
            let block = library.transaction(|library| {
                let block = find(library, name)?;
                library.delete_block(block.id)?;
                Ok::<_, CoreError>(block)
            })?;
            out.emit(&block, || {
                println!("Deleted {} (tracks are untouched)", block.name);
            });
        }
    }
    Ok(())
}

fn list(library: &Library, out: &Output) -> Result<(), CoreError> {
    let blocks = library.blocks()?;
    let tracks = library.tracks()?;
    out.emit(&blocks, || {
        if blocks.is_empty() {
            println!("No blocks yet. Create one with `overtone-cli block create <name> <tracks>`.");
            return;
        }
        let mut t = table(&["Block", "#", "Track"]);
        for block in &blocks {
            if block.tracks.is_empty() {
                t.add_row(vec![block.name.clone(), String::new(), String::new()]);
            }
            for (at, entry) in block.tracks.iter().enumerate() {
                let track = tracks.iter().find(|track| track.id == entry.track_id);
                t.add_row(vec![
                    if at == 0 {
                        block.name.clone()
                    } else {
                        String::new()
                    },
                    (at + 1).to_string(),
                    track.map_or_else(String::new, |track| track.path.clone()),
                ]);
            }
        }
        println!("{t}");
    });
    Ok(())
}
