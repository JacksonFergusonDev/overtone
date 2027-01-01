use clap::Subcommand;
use overtone_companion::edits;
use overtone_core::CoreError;
use overtone_core::library::Library;
use overtone_core::model::TrackId;

use super::{find_vibe, parse_vibe, resolve_track};
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub enum VibeCommand {
    /// List vibes with their track counts.
    Ls,
    /// Create a vibe. Nested vibes use `/`, for example `Dubs/Deep`.
    Create { vibe: String },
    /// Rename or move a vibe; vibes nested inside it move too.
    Rename { vibe: String, new_name: String },
    /// Delete a vibe and the vibes nested inside it. Tracks are untouched.
    Delete { vibe: String },
    /// Add tracks (ids or paths) to a vibe, creating the vibe if needed.
    Add {
        vibe: String,
        #[arg(required = true)]
        tracks: Vec<String>,
    },
    /// Remove tracks (ids or paths) from a vibe.
    Rm {
        vibe: String,
        #[arg(required = true)]
        tracks: Vec<String>,
    },
}

pub fn run(library: &mut Library, command: &VibeCommand, out: &Output) -> Result<(), CoreError> {
    match command {
        VibeCommand::Ls => {
            let vibes = library.vibes()?;
            let collisions = library.hashtag_prefix_collisions()?;
            out.emit(&vibes, || {
                if vibes.is_empty() {
                    println!("No vibes yet. Create one with `overtone-cli vibe create <name>`.");
                    return;
                }
                let mut t = table(&["Vibe", "Tracks", "Hashtag"]);
                for vibe in &vibes {
                    let indent = "  ".repeat(vibe.path.depth() - 1);
                    t.add_row(vec![
                        format!("{indent}{}", vibe.path.name()),
                        vibe.track_count.to_string(),
                        vibe.path.hashtag(),
                    ]);
                }
                println!("{t}");
                for (short, long) in &collisions {
                    println!(
                        "note: a Comment rule matching {} also matches {}",
                        short.hashtag(),
                        long.hashtag()
                    );
                }
            });
        }
        VibeCommand::Create { vibe } => {
            let path = parse_vibe(vibe)?;
            let created = library.transaction(|library| edits::create_vibe(library, &path))?;
            out.emit(&created, || println!("Vibe {}", created.path));
        }
        VibeCommand::Rename { vibe, new_name } => {
            let old_path = parse_vibe(vibe)?;
            let new_path = parse_vibe(new_name)?;
            let (existing, renamed) = library.transaction(|library| {
                let existing = find_vibe(library, &old_path)?;
                let renamed = edits::rename_vibe(library, existing.id, &new_path)?;
                Ok::<_, CoreError>((existing, renamed))
            })?;
            out.emit(&renamed, || {
                println!("Renamed {} to {}", existing.path, renamed.path);
            });
        }
        VibeCommand::Delete { vibe } => {
            let path = parse_vibe(vibe)?;
            let existing = library.transaction(|library| {
                let existing = find_vibe(library, &path)?;
                edits::delete_vibe(library, existing.id)?;
                Ok::<_, CoreError>(existing)
            })?;
            out.emit(&existing, || {
                println!("Deleted {} (tracks are untouched)", existing.path);
            });
        }
        VibeCommand::Add { vibe, tracks } => {
            let path = parse_vibe(vibe)?;
            let (ids, updated) = library.transaction(|library| {
                let ids = resolve_all(library, tracks)?;
                let updated = edits::assign_vibe_at_path(library, &ids, &path)?;
                Ok::<_, CoreError>((ids, updated))
            })?;
            out.emit(&updated, || {
                println!(
                    "Added {} track(s) to {} ({} total)",
                    ids.len(),
                    updated.path,
                    updated.track_count
                );
            });
        }
        VibeCommand::Rm { vibe, tracks } => {
            let path = parse_vibe(vibe)?;
            let (ids, updated) = library.transaction(|library| {
                let target = find_vibe(library, &path)?;
                let ids = resolve_all(library, tracks)?;
                edits::unassign_vibe(library, &ids, target.id)?;
                let updated = library.vibe(target.id)?;
                Ok::<_, CoreError>((ids, updated))
            })?;
            out.emit(&updated, || {
                println!(
                    "Removed {} track(s) from {} ({} left)",
                    ids.len(),
                    updated.path,
                    updated.track_count
                );
            });
        }
    }
    Ok(())
}

fn resolve_all(library: &Library, selectors: &[String]) -> Result<Vec<TrackId>, CoreError> {
    selectors
        .iter()
        .map(|s| resolve_track(library, s).map(|t| t.id))
        .collect()
}
