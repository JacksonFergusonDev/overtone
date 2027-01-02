//! Command-line companion for Overtone.
//!
//! Every command supports `--json`: stdout then carries only the JSON
//! payload (or `{"error": {...}}` on failure) and nothing decorative.
//!
//! A command that works through several items exits nonzero only when it
//! tried some and none succeeded ([`Output::finish_batch`]).

mod commands;
mod output;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use overtone_core::CoreError;

use crate::commands::{
    apple, audit, backup, blocks, check, convert, duplicates, energy, export, health, history,
    identify, key_bpm, meta, plans, repair, roots, scan, sync, tag, tracks, usb, vibes,
};
use crate::output::Output;

#[derive(Debug, Parser)]
#[command(
    name = "overtone-cli",
    version,
    about = "Manage your Overtone DJ library from the terminal"
)]
struct Cli {
    /// Emit machine-readable JSON on stdout and suppress decorative output.
    #[arg(long, global = true)]
    json: bool,

    /// Library database to use instead of the one shared with the desktop app.
    #[arg(long, global = true, value_name = "PATH", env = "OVERTONE_LIBRARY")]
    library: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Show library status and version information.
    Status,
    /// Review library health findings and trend history.
    Health(health::HealthArgs),
    /// Back up, compare, and recover library organization.
    #[command(subcommand)]
    Backup(backup::BackupCommand),
    /// Manage the folders Overtone indexes.
    #[command(subcommand)]
    Roots(roots::RootsCommand),
    /// Index audio files in your folders. Files are only read, never changed.
    Scan(scan::ScanArgs),
    /// Check audio quality: flags likely fake lossless, upscaled, and fake
    /// hi-res files for you to review. Never deletes or moves anything.
    Audit(audit::AuditArgs),
    /// Check audio quality of files, folders, or archives (.zip, .7z)
    /// without importing them into your library.
    Check(check::CheckArgs),
    /// Record your verdict on a flagged track after listening.
    Review(audit::ReviewArgs),
    /// Render a track's spectrogram to a PNG for visual inspection.
    Spectrogram(audit::SpectrogramArgs),
    /// Find copies and possible extended edits in the indexed library.
    Duplicates(duplicates::DuplicatesArgs),
    /// List tracks.
    Ls(tracks::LsArgs),
    /// Show one track in detail.
    Show(tracks::ShowArgs),
    /// Create, rename, and assign vibes.
    #[command(subcommand)]
    Vibe(vibes::VibeCommand),
    /// Create and edit blocks: short ordered chains of tracks that mix well.
    #[command(subcommand)]
    Block(blocks::BlockCommand),
    /// Plan sets: blocks in the order you mean to play them.
    #[command(subcommand)]
    Plan(plans::PlanCommand),
    /// Rate how much energy your tracks have, for planning sets.
    #[command(subcommand)]
    Energy(energy::EnergyCommand),
    /// See where each metadata value came from, set your own values, and
    /// review lookup suggestions.
    #[command(subcommand)]
    Meta(meta::MetaCommand),
    /// Mirror vibes into Comment tags in your audio files (opt-in).
    #[command(subcommand)]
    Tag(tag::TagCommand),
    /// Convert WAV and AIFF tracks to FLAC beside the originals, verified
    /// sample for sample, with tags, artwork, and Serato cues carried over.
    /// Previews unless --write.
    Convert(convert::ConvertArgs),
    /// Write repaired copies of tracks that DJ apps may refuse (a wrong
    /// extension, a tag in front of FLAC audio, junk before MP3 audio, an
    /// APE tag), verified to hold identical audio. Originals stay the
    /// tracks until relocation. Previews unless --write.
    Repair(repair::RepairArgs),
    /// Write copies of tracks in another format (CDJ-safe AIFF, AAC, MP3,
    /// FLAC, WAV) into a folder. Originals are only read.
    Export(export::ExportArgs),
    /// Update USB drives using saved destinations, players, and layouts.
    #[command(subcommand)]
    Usb(usb::UsbCommand),
    /// Import key and BPM from Serato, Traktor, and Rekordbox libraries,
    /// for tracks whose files don't carry them. DJ app libraries are only
    /// read.
    KeyBpm(key_bpm::KeyBpmArgs),
    /// Import what you've played from Serato and see what it says.
    #[command(subcommand)]
    History(history::HistoryCommand),
    /// Name a song in a DJ set or another recording by its sound (off until
    /// you turn it on).
    #[command(subcommand)]
    Identify(identify::IdentifyCommand),
    /// Sync vibes to DJ software. Close the DJ app first.
    #[command(subcommand)]
    Sync(sync::SyncCommand),
    /// Use Apple's on-device frameworks where this Mac has them.
    #[command(subcommand)]
    Apple(apple::AppleCommand),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let out = Output::new(cli.json);
    match run(&cli, &out) {
        Ok(()) => out.exit_code(),
        Err(err) => {
            out.error(&err);
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli, out: &Output) -> Result<(), CoreError> {
    if let Command::Backup(command) = &cli.command {
        return backup::run(command, cli.library.as_deref(), out);
    }
    // Standalone commands that don't touch the library.
    if let Command::Check(args) = &cli.command {
        return check::run(args, out);
    }
    if let Command::Apple(command) = &cli.command
        && !matches!(command, apple::AppleCommand::Map(_))
    {
        return apple::run(command, out);
    }
    let (mut library, path) = overtone_core::open_library(cli.library.as_deref())?;
    match &cli.command {
        Command::Status => {
            let status = overtone_core::status(&library, &path)?;
            out.emit(&status, || {
                println!("Overtone {}", status.version);
                println!("Library: {}", status.library_path);
                println!(
                    "Tracks: {} ({} missing)",
                    status.library.track_count, status.library.missing_count
                );
                println!("Vibes: {}", status.library.vibe_count);
                println!("Needs review: {}", status.library.needs_review_count);
            });
            Ok(())
        }
        Command::Roots(command) => roots::run(&library, command, out),
        Command::Health(args) => health::run(&library, args, out),
        Command::Scan(args) => scan::run(&mut library, args, out),
        Command::Audit(args) => audit::audit(&mut library, args, out),
        Command::Review(args) => audit::review(&library, args, out),
        Command::Spectrogram(args) => audit::spectrogram(&library, args, out),
        Command::Meta(command) => meta::run(&mut library, command, out),
        Command::Tag(command) => tag::run(&mut library, command, out),
        Command::Duplicates(args) => duplicates::run(&library, args, out),
        Command::Ls(args) => tracks::ls(&library, args, out),
        Command::Show(args) => tracks::show(&library, args, out),
        Command::Vibe(command) => vibes::run(&mut library, command, out),
        Command::Block(command) => blocks::run(&library, command, out),
        Command::Plan(command) => plans::run(&library, command, out),
        Command::Energy(command) => energy::run(&library, command, out),
        Command::Convert(args) => convert::run(&library, args, out),
        Command::Export(args) => export::run(&library, args, out),
        Command::Usb(command) => usb::run(&library, command, out),
        Command::Repair(args) => repair::run(&mut library, args, out),
        Command::KeyBpm(args) => key_bpm::run(&mut library, args, out),
        Command::History(command) => history::run(&library, command, out),
        Command::Identify(command) => identify::run(&library, command, out),
        Command::Sync(command) => sync::run(&library, command, out),
        Command::Apple(apple::AppleCommand::Map(args)) => apple::map(&mut library, args, out),
        Command::Check(_) | Command::Apple(_) | Command::Backup(_) => {
            unreachable!("handled before opening the library")
        }
    }
}
