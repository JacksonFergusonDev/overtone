use clap::Subcommand;
use overtone_companion::{CompanionOp, outbox};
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
            let created = library.transaction(|library| {
                let created = library.create_vibe(&path)?;
                outbox::record_global_op(
                    library,
                    &CompanionOp::VibeCreate {
                        path: created.path.to_string(),
                    },
                )?;
                Ok::<_, CoreError>(created)
            })?;
            out.emit(&created, || println!("Vibe {}", created.path));
        }
        VibeCommand::Rename { vibe, new_name } => {
            let old_path = parse_vibe(vibe)?;
            let new_path = parse_vibe(new_name)?;
            let (existing, renamed) = library.transaction(|library| {
                let existing = find_vibe(library, &old_path)?;
                let renamed = library.rename_vibe(existing.id, &new_path)?;
                if existing.path != renamed.path {
                    let remote_ids = outbox::remote_vibe_ids(library, existing.id)?;
                    outbox::record_global_vibe_op(
                        library,
                        &CompanionOp::VibeRename {
                            old_slug: existing.path.slug(),
                            new_path: renamed.path.to_string(),
                            vibe_id: None,
                        },
                        &remote_ids,
                    )?;
                }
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
                // Read first: the mapping goes with the Vibe.
                let remote_ids = outbox::remote_vibe_ids(library, existing.id)?;
                library.delete_vibe(existing.id)?;
                outbox::record_global_vibe_op(
                    library,
                    &CompanionOp::VibeDelete {
                        slug: existing.path.slug(),
                        vibe_id: None,
                    },
                    &remote_ids,
                )?;
                Ok::<_, CoreError>(existing)
            })?;
            out.emit(&existing, || {
                println!("Deleted {} (tracks are untouched)", existing.path);
            });
        }
        VibeCommand::Add { vibe, tracks } => {
            let path = parse_vibe(vibe)?;
            let (ids, updated) = library.transaction(|library| {
                let existed = library.vibe_by_path(&path)?.is_some();
                let target = library.create_vibe(&path)?;
                let ids = resolve_all(library, tracks)?;
                library.assign_vibe(&ids, target.id)?;
                if existed {
                    outbox::record_vibe_unknown_to_hosts(library, &ids, target.id, &target.path)?;
                } else {
                    outbox::record_global_op(
                        library,
                        &CompanionOp::VibeCreate {
                            path: target.path.to_string(),
                        },
                    )?;
                }
                let slug = target.path.slug();
                for &track_id in &ids {
                    let vibe_slug = slug.clone();
                    outbox::record_track_vibe_op(
                        library,
                        track_id,
                        Some(target.id),
                        |remote_track_id| CompanionOp::VibeAssign {
                            remote_track_id,
                            vibe_slug,
                            vibe_id: None,
                        },
                    )?;
                }
                let updated = library.vibe(target.id)?;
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
                library.unassign_vibe(&ids, target.id)?;
                let slug = target.path.slug();
                for &track_id in &ids {
                    let vibe_slug = slug.clone();
                    outbox::record_track_vibe_op(
                        library,
                        track_id,
                        Some(target.id),
                        |remote_track_id| CompanionOp::VibeUnassign {
                            remote_track_id,
                            vibe_slug,
                            vibe_id: None,
                        },
                    )?;
                }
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
