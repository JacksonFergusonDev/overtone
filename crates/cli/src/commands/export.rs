use std::path::PathBuf;

use clap::builder::PossibleValuesParser;
use clap::{Args, ValueEnum};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use overtone_core::CoreError;
use overtone_core::export::{self, ExportFormat, ExportOptions, ExportSettings};
use overtone_core::library::{Library, LibraryError};
use overtone_core::model::TrackId;
use overtone_core::players::{self, Player, PlayerAction, PlayerExportPlan};

use super::{find_vibe, parse_vibe, resolve_track};
use crate::output::Output;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Format {
    /// AAC in .m4a (256 kbps by default).
    Aac,
    /// MP3, constant bitrate (320 kbps by default).
    Mp3,
    Flac,
    Aiff,
    Wav,
    /// AIFF, 16-bit, 44.1 kHz: plays on every CDJ.
    Cdj,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    /// Tracks to export (ids or paths).
    tracks: Vec<String>,
    /// Export every track directly in this vibe.
    #[arg(long)]
    vibe: Option<String>,
    /// Folder to write the copies into. Existing files are never replaced.
    #[arg(long, value_name = "FOLDER")]
    to: PathBuf,
    #[arg(long, value_enum, default_value = "cdj", conflicts_with = "player")]
    format: Format,
    /// The player you'll play the copies on. Repeat it for a booth with
    /// several models. Files the players read are copied with their audio
    /// untouched, the rest converted to AIFF, and the drive checked first.
    #[arg(long, value_parser = PossibleValuesParser::new(Player::ALL.map(Player::id)))]
    player: Vec<String>,
    /// With --player: print the check and write nothing.
    #[arg(long, requires = "player")]
    dry_run: bool,
    /// Bitrate in kbps for AAC and MP3.
    #[arg(long, conflicts_with = "player")]
    bitrate: Option<u32>,
    /// Sample rate in Hz, for example 44100.
    #[arg(long, conflicts_with = "player")]
    sample_rate: Option<u32>,
    /// 16 or 24, for FLAC, AIFF, and WAV.
    #[arg(long, value_parser = ["16", "24"], conflicts_with = "player")]
    bit_depth: Option<String>,
    /// Files to encode at once.
    #[arg(long, default_value_t = overtone_core::audit::DEFAULT_AUDIT_THREADS)]
    threads: usize,
}

pub fn run(library: &Library, args: &ExportArgs, out: &Output) -> Result<(), CoreError> {
    let mut ids: Vec<TrackId> = args
        .tracks
        .iter()
        .map(|t| resolve_track(library, t).map(|t| t.id))
        .collect::<Result<_, _>>()?;
    if let Some(vibe) = &args.vibe {
        let vibe = find_vibe(library, &parse_vibe(vibe)?)?;
        for track in library.tracks()? {
            if track.vibes.contains(&vibe.id)
                && track.missing_since.is_none()
                && !ids.contains(&track.id)
            {
                ids.push(track.id);
            }
        }
    }
    if ids.is_empty() {
        return Err(CoreError::Library(LibraryError::NotFoundByName {
            kind: "tracks to export",
            name: "(pass track ids or paths, or --vibe)".into(),
        }));
    }
    if !args.player.is_empty() {
        let list: Vec<Player> = args
            .player
            .iter()
            .filter_map(|p| Player::parse(p))
            .collect();
        return run_for_players(library, &ids, &list, args, out);
    }
    let mut settings = match args.format {
        Format::Cdj => ExportSettings::cdj(),
        other => ExportSettings {
            format: match other {
                Format::Aac => ExportFormat::Aac,
                Format::Mp3 => ExportFormat::Mp3,
                Format::Flac => ExportFormat::Flac,
                Format::Aiff => ExportFormat::Aiff,
                Format::Wav | Format::Cdj => ExportFormat::Wav,
            },
            bitrate_kbps: None,
            sample_rate_hz: None,
            bit_depth: None,
        },
    };
    settings.bitrate_kbps = args.bitrate.or(settings.bitrate_kbps);
    settings.sample_rate_hz = args.sample_rate.or(settings.sample_rate_hz);
    if let Some(bits) = &args.bit_depth {
        settings.bit_depth = bits.parse().ok();
    }

    let bar = if out.is_json() {
        ProgressBar::hidden()
    } else {
        ProgressBar::with_draw_target(Some(ids.len() as u64), ProgressDrawTarget::stderr())
    };
    bar.set_style(
        ProgressStyle::with_template("Exporting {wide_bar} {pos}/{len} {eta}")
            .expect("valid template"),
    );
    let report = export::export_tracks(
        library,
        &ids,
        &args.to,
        &settings,
        &ExportOptions {
            threads: args.threads.max(1),
            cancel: None,
        },
        overtone_core::fs::ProtectedRoots::global(),
        &|p| bar.set_position(u64::from(p.done)),
    )?;
    bar.finish_and_clear();
    out.emit(&report, || {
        println!(
            "Exported {} track(s) to {} as {}; your originals were only read",
            report.exported.len(),
            args.to.display(),
            settings.format.extension()
        );
        for failure in &report.failures {
            println!("  track {}: {}", failure.track_id.0, failure.message);
        }
        println!(
            "Copies carry tags and artwork, not Serato or Traktor cue data; analyze them in your DJ app."
        );
    });
    out.finish_batch(report.exported.len(), report.failures.len());
    Ok(())
}

fn track_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

fn print_plan(plan: &PlayerExportPlan) {
    let names: Vec<&str> = plan.players.iter().map(|p| p.name()).collect();
    println!(
        "For {}: {} copy as they are, {} convert to AIFF, {} left out",
        names.join(", "),
        plan.copy_count,
        plan.convert_count,
        plan.skip_count
    );
    if let Some(volume) = &plan.volume {
        println!(
            "Drive: {} ({})",
            volume.mount_point,
            volume.file_system.label()
        );
    }
    for problem in &plan.problems {
        println!("Problem: {problem}");
    }
    for track in &plan.tracks {
        let label = match &track.action {
            PlayerAction::Copy if track.warnings.is_empty() => continue,
            PlayerAction::Copy => "copy",
            PlayerAction::Convert { .. } => "convert",
            PlayerAction::Skip => "leave out",
        };
        println!("  {label}: {}", track_name(&track.path));
        for line in track.reasons.iter().chain(&track.warnings) {
            println!("    {line}");
        }
    }
    for note in &plan.notes {
        println!("Note: {note}");
    }
}

fn run_for_players(
    library: &Library,
    ids: &[TrackId],
    list: &[Player],
    args: &ExportArgs,
    out: &Output,
) -> Result<(), CoreError> {
    let plan = players::plan_player_export(library, ids, &args.to, list)?;
    if args.dry_run {
        out.emit(&plan, || print_plan(&plan));
        return Ok(());
    }
    if !plan.can_export() {
        if !out.is_json() {
            print_plan(&plan);
        }
        return Err(CoreError::ExportRefused(plan.problems.join(" ")));
    }
    let bar = if out.is_json() {
        ProgressBar::hidden()
    } else {
        ProgressBar::with_draw_target(
            Some(u64::from(plan.copy_count + plan.convert_count)),
            ProgressDrawTarget::stderr(),
        )
    };
    bar.set_style(
        ProgressStyle::with_template("Exporting {wide_bar} {pos}/{len} {eta}")
            .expect("valid template"),
    );
    let report = export::export_for_players(
        library,
        ids,
        &args.to,
        list,
        &ExportOptions {
            threads: args.threads.max(1),
            cancel: None,
        },
        overtone_core::fs::ProtectedRoots::global(),
        &|p| bar.set_position(u64::from(p.done)),
    )?;
    bar.finish_and_clear();
    out.emit(&report, || {
        println!(
            "Exported {} track(s) to {}; your originals were only read",
            report.exported.len(),
            args.to.display(),
        );
        for skipped in &report.skipped {
            println!("  left out track {}: {}", skipped.track_id.0, skipped.message);
        }
        for failure in &report.failures {
            println!("  track {}: {}", failure.track_id.0, failure.message);
        }
        println!(
            "Copies carry tags and artwork, not cue points or beatgrids; players browse them by folder."
        );
    });
    out.finish_batch(report.exported.len(), report.failures.len());
    Ok(())
}
