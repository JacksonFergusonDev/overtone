use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use clap::builder::PossibleValuesParser;
use clap::{Args, Subcommand, ValueEnum};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use overtone_core::CoreError;
use overtone_core::export::usb::{self, UsbAction, UsbLayout, UsbPlan, UsbProfile, UsbSelection};
use overtone_core::library::{Library, LibraryError};
use overtone_core::players::Player;

use super::{find_vibe, parse_vibe, resolve_track};
use crate::output::Output;

#[derive(Debug, Subcommand)]
pub enum UsbCommand {
    /// Save and manage destination settings.
    #[command(subcommand)]
    Profile(ProfileCommand),
    /// Check what the next export would change.
    Preview(SelectionArgs),
    /// Export incrementally. Run again with the same selection to resume.
    Export(SelectionArgs),
}

#[derive(Debug, Subcommand)]
pub enum ProfileCommand {
    /// List the saved USB export profiles.
    List,
    /// Save a new profile or update one with the same name.
    Save(ProfileArgs),
    /// Remove saved settings for a profile. Files on the drive are kept.
    Remove { name: String },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Layout {
    Flat,
    VibeFolders,
}

#[derive(Debug, Args)]
pub struct ProfileArgs {
    name: String,
    /// An existing folder on the destination drive.
    #[arg(long, value_name = "FOLDER")]
    to: PathBuf,
    /// Repeat for several player models.
    #[arg(long, required = true, value_parser = PossibleValuesParser::new(Player::ALL.map(Player::id)))]
    player: Vec<String>,
    /// Include nested vibes when exporting a vibe.
    #[arg(long)]
    recursive: bool,
    /// Put copies in one folder or build the vibe's folder tree.
    #[arg(long, value_enum, default_value = "flat")]
    layout: Layout,
    /// Write a UTF-8 M3U playlist containing relative paths.
    #[arg(long)]
    playlist: bool,
    /// Write Pioneer/AlphaTheta CDJ Device Library (PIONEER/rekordbox/export.pdb and USBANLZ).
    #[arg(long)]
    device_library: bool,
}

#[derive(Debug, Args)]
pub struct SelectionArgs {
    /// A saved USB export profile.
    profile: String,
    /// Include tracks from this vibe.
    #[arg(long, required_unless_present = "tracks")]
    vibe: Option<String>,
    /// Include these tracks by ID or path.
    tracks: Vec<String>,
}

fn selection(
    library: &Library,
    args: &SelectionArgs,
) -> Result<(UsbProfile, UsbSelection), CoreError> {
    let name = args.profile.trim().to_lowercase();
    let profile = usb::profiles(library)?
        .into_iter()
        .find(|profile| profile.name.to_lowercase() == name)
        .ok_or_else(|| LibraryError::NotFoundByName {
            kind: "USB export profile",
            name: args.profile.clone(),
        })?;
    let vibe_id = args
        .vibe
        .as_ref()
        .map(|name| {
            parse_vibe(name)
                .and_then(|path| find_vibe(library, &path))
                .map(|vibe| vibe.id)
        })
        .transpose()?;
    let track_ids = args
        .tracks
        .iter()
        .map(|track| resolve_track(library, track).map(|track| track.id))
        .collect::<Result<_, _>>()?;
    Ok((profile, UsbSelection { vibe_id, track_ids }))
}

fn print_plan(plan: &UsbPlan) {
    let count = |action| {
        plan.entries
            .iter()
            .filter(|entry| entry.action == action)
            .count()
    };
    println!(
        "{} additions, {} updates, {} unchanged, {} missing sources, {} conflicts, {} skipped",
        count(UsbAction::Add),
        count(UsbAction::Update),
        count(UsbAction::Unchanged),
        count(UsbAction::Missing),
        count(UsbAction::Conflict),
        count(UsbAction::Skipped),
    );
    println!(
        "About {} MB needed and {} seconds to write",
        plan.estimated_bytes.div_ceil(1_000_000),
        plan.estimated_seconds
    );
    if let Some(volume) = &plan.volume {
        println!(
            "{} MB free on {} ({})",
            volume.available_bytes / 1_000_000,
            volume.mount_point,
            volume.file_system.label()
        );
    }
    if plan.retained > 0 {
        println!(
            "{} previously exported files outside this selection will stay on the drive.",
            plan.retained
        );
    }
    for entry in plan
        .entries
        .iter()
        .chain(plan.playlist.iter())
        .chain(plan.device_library.iter())
        .filter(|entry| entry.action != UsbAction::Unchanged || !entry.message.is_empty())
    {
        let label = match entry.action {
            UsbAction::Add => "Add",
            UsbAction::Update => "Update",
            UsbAction::Unchanged => "Unchanged",
            UsbAction::Missing => "Missing source",
            UsbAction::Conflict => "Conflict",
            UsbAction::Skipped => "Left out",
        };
        println!(
            "  {label}: {}",
            entry.path.as_deref().unwrap_or(&entry.source)
        );
        if !entry.message.is_empty() {
            println!("    {}", entry.message);
        }
    }
    for problem in &plan.problems {
        println!("Problem: {problem}");
    }
    for note in &plan.notes {
        println!("{note}");
    }
}

pub fn run(library: &Library, command: &UsbCommand, out: &Output) -> Result<(), CoreError> {
    match command {
        UsbCommand::Profile(ProfileCommand::List) => {
            let profiles = usb::profiles(library)?;
            out.emit(&profiles, || {
                for profile in &profiles {
                    println!("{}\t{}", profile.name, profile.folder);
                }
            });
        }
        UsbCommand::Profile(ProfileCommand::Save(args)) => {
            let profile = usb::save_profile(
                library,
                UsbProfile {
                    name: args.name.clone(),
                    folder: args.to.display().to_string(),
                    players: args
                        .player
                        .iter()
                        .filter_map(|player| Player::parse(player))
                        .collect(),
                    recursive: args.recursive,
                    layout: match args.layout {
                        Layout::Flat => UsbLayout::Flat,
                        Layout::VibeFolders => UsbLayout::VibeFolders,
                    },
                    playlist: args.playlist,
                    device_library: args.device_library,
                },
            )?;
            out.emit(&profile, || {
                println!("Saved USB export profile {}", profile.name);
            });
        }
        UsbCommand::Profile(ProfileCommand::Remove { name }) => {
            usb::delete_profile(library, name)?;
            out.emit(&serde_json::json!({ "removed": name }), || {
                println!("Removed USB export profile {name}");
            });
        }
        UsbCommand::Preview(args) => {
            let (profile, selection) = selection(library, args)?;
            let plan = usb::preview(
                library,
                &profile,
                &selection,
                overtone_core::fs::ProtectedRoots::global(),
            )?;
            out.emit(&plan, || print_plan(&plan));
        }
        UsbCommand::Export(args) => {
            let (profile, selection) = selection(library, args)?;
            let bar = if out.is_json() {
                ProgressBar::hidden()
            } else {
                ProgressBar::with_draw_target(None, ProgressDrawTarget::stderr())
            };
            bar.set_style(
                ProgressStyle::with_template("Exporting {wide_bar} {pos}/{len} {eta}")
                    .expect("valid template"),
            );
            let report = usb::export(
                library,
                &profile,
                &selection,
                None,
                overtone_core::fs::ProtectedRoots::global(),
                &AtomicBool::new(false),
                &|progress| {
                    bar.set_length(u64::from(progress.total));
                    bar.set_position(u64::from(progress.done));
                },
            )?;
            bar.finish_and_clear();
            out.emit(&report, || {
                let mut extras = String::new();
                if report.playlist_written {
                    extras.push_str(", playlist written");
                }
                if report.device_library_written {
                    extras.push_str(&format!(
                        ", CDJ device library written ({} ANLZ files)",
                        report.anlz_written
                    ));
                }
                println!(
                    "Exported {} track copies, {} unchanged, {} left out, {} failed{extras}",
                    report.tracks.exported.len(),
                    report.unchanged,
                    report.tracks.skipped.len(),
                    report.tracks.failures.len(),
                );
                for item in report.tracks.skipped.iter().chain(&report.tracks.failures) {
                    println!("  Track {}: {}", item.track_id.0, item.message);
                }
                if let Some(error) = &report.playlist_error {
                    println!("  Playlist: {error}");
                }
                if let Some(error) = &report.device_library_error {
                    println!("  Device library: {error}");
                }
            });
            out.finish_batch(
                report.tracks.exported.len()
                    + usize::from(report.playlist_written)
                    + usize::from(report.device_library_written),
                report.tracks.failures.len()
                    + usize::from(report.playlist_error.is_some())
                    + usize::from(report.device_library_error.is_some()),
            );
        }
    }
    Ok(())
}
