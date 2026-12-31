//! Library snapshots, selective recovery and portable archive commands.

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum};
use overtone_core::library::{BackupPolicy, BackupReason, Library, OrganizationKind};
use overtone_core::players::human_bytes;
use overtone_core::{CoreError, backups};

use crate::output::Output;

const MIB: u64 = 1024 * 1024;

#[derive(Debug, Subcommand)]
pub enum BackupCommand {
    /// List snapshots and retention settings.
    List,
    /// Save a verified snapshot of the library now.
    Create,
    /// Set retention limits. Without options, show the current limits.
    Policy(PolicyArgs),
    /// Test restoration of a snapshot in a temporary library.
    Verify {
        /// Snapshot ID from backup list.
        snapshot: String,
    },
    /// Compare a snapshot with the current library.
    Preview {
        /// Snapshot ID from backup list.
        snapshot: String,
    },
    /// Recover explicitly selected differences from a snapshot.
    Recover {
        /// Snapshot ID from backup list.
        snapshot: String,
        /// Difference ID from backup preview. Repeat for each change to recover.
        #[arg(long = "select", required = true, value_name = "CHANGE_ID")]
        selected: Vec<String>,
    },
    /// Show changes to Vibes, memberships, reviews and metadata overrides.
    History(HistoryArgs),
    /// Export a portable library archive, including history and excluding audio.
    Export {
        archive: PathBuf,
        /// Export a saved snapshot instead of the current library.
        #[arg(long)]
        snapshot: Option<String>,
    },
    /// Test an archive for a successful restore.
    VerifyArchive { archive: PathBuf },
    /// Import an archive into the current empty library.
    Import { archive: PathBuf },
    /// Restore an archive as a new database at the --library path.
    Restore { archive: PathBuf },
}

#[derive(Debug, Args)]
pub struct PolicyArgs {
    /// Maximum number of managed snapshots to keep.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    keep: Option<u32>,
    /// Maximum combined snapshot size in MiB. The newest snapshot is always kept.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=u64::MAX / MIB))]
    max_mib: Option<u64>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Kind {
    Vibe,
    Membership,
    Review,
    Override,
}

impl From<Kind> for OrganizationKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Vibe => Self::Vibe,
            Kind::Membership => Self::Membership,
            Kind::Review => Self::Review,
            Kind::Override => Self::Override,
        }
    }
}

#[derive(Debug, Args)]
pub struct HistoryArgs {
    /// Show only entries older than this event ID.
    #[arg(long)]
    before: Option<i64>,
    /// Number of events to show, up to 500.
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=500))]
    limit: u32,
    /// Show events of this kind.
    #[arg(long)]
    kind: Option<Kind>,
}

fn label(reason: BackupReason) -> &'static str {
    match reason {
        BackupReason::Automatic => "Automatic",
        BackupReason::Manual => "Manual",
        BackupReason::BeforeMigration => "Before migration",
        BackupReason::BeforeBulkEdit => "Before bulk edit",
        BackupReason::BeforeRecovery => "Before recovery",
    }
}

pub fn run(
    command: &BackupCommand,
    explicit: Option<&Path>,
    out: &Output,
) -> Result<(), CoreError> {
    match command {
        BackupCommand::VerifyArchive { archive } => {
            let result = Library::verify_archive(archive)?;
            out.emit(&result, || {
                println!(
                    "Archive restored successfully in a temporary library (schema {}).",
                    result.schema_version
                );
            });
        }
        BackupCommand::Restore { archive } => {
            let path = overtone_core::library_path(explicit)?;
            let result =
                backups::restore_new(archive, &path, overtone_core::fs::ProtectedRoots::global())?;
            out.emit(&result, || {
                println!("Restored library to {}", path.display());
            });
        }
        _ => {
            let path = overtone_core::library_path(explicit)?;
            overtone_core::fs::ProtectedRoots::global().check(&path)?;
            let library = Library::open_for_backup_work(&path)?;
            return run_in_library(&library, &path, command, out);
        }
    }
    Ok(())
}

fn run_in_library(
    library: &Library,
    path: &Path,
    command: &BackupCommand,
    out: &Output,
) -> Result<(), CoreError> {
    match command {
        BackupCommand::List => {
            let status = library.backup_status()?;
            out.emit(&status, || {
                println!("{}", status.directory);
                for snapshot in &status.snapshots {
                    println!(
                        "{}  {}  {}",
                        snapshot.id,
                        label(snapshot.reason),
                        human_bytes(snapshot.bytes, f64::round)
                    );
                }
            });
        }
        BackupCommand::Create => {
            let snapshot = library.create_backup()?;
            out.emit(&snapshot, || println!("Saved {}", snapshot.id));
        }
        BackupCommand::Policy(args) => {
            let previous = library.backup_policy()?;
            let policy = if args.keep.is_some() || args.max_mib.is_some() {
                library
                    .update_backup_policy(BackupPolicy {
                        max_snapshots: args.keep.unwrap_or(previous.max_snapshots),
                        max_bytes: args.max_mib.map_or(previous.max_bytes, |mib| mib * MIB),
                    })?
                    .policy
            } else {
                previous
            };
            out.emit(&policy, || {
                println!(
                    "Keep up to {} snapshots and {} MiB",
                    policy.max_snapshots,
                    policy.max_bytes / MIB
                );
            });
        }
        BackupCommand::Verify { snapshot } => {
            let verification = library.verify_backup(snapshot)?;
            out.emit(&verification, || {
                println!(
                    "Snapshot restored successfully in a temporary library (schema {}).",
                    verification.schema_version
                );
            });
        }
        BackupCommand::Preview { snapshot } => {
            let changes = library.preview_recovery(snapshot)?;
            out.emit(&changes, || {
                if changes.is_empty() {
                    println!("No organization differences.");
                }
                for change in &changes {
                    println!(
                        "{}  {}  {}  {} → {}",
                        change.id,
                        change.label,
                        change.track_path.as_deref().unwrap_or(""),
                        change.current.as_deref().unwrap_or("—"),
                        change.snapshot.as_deref().unwrap_or("—")
                    );
                    if let Some(reason) = &change.unavailable {
                        println!("  {reason}");
                    }
                }
            });
        }
        BackupCommand::Recover { snapshot, selected } => {
            let result = library.recover_organization(snapshot, selected)?;
            out.emit(&result, || {
                println!(
                    "Recovered {} changes. Previous state: {}",
                    result.applied, result.backup.id
                );
            });
        }
        BackupCommand::History(args) => {
            let events =
                library.organization_history(args.before, args.limit, args.kind.map(Into::into))?;
            out.emit(&events, || {
                for event in &events {
                    println!(
                        "{}  {}  {}  {}  {}  {} → {}",
                        event.id,
                        event.occurred_at,
                        event.kind.as_str(),
                        event.label,
                        event.track_path.as_deref().unwrap_or(""),
                        event.previous.as_deref().unwrap_or("—"),
                        event.current.as_deref().unwrap_or("—")
                    );
                }
            });
        }
        BackupCommand::Export { archive, snapshot } => {
            let verification = backups::export(
                library,
                archive,
                snapshot.as_deref(),
                overtone_core::fs::ProtectedRoots::global(),
            )?;
            out.emit(&verification, || println!("Exported {}", archive.display()));
        }
        BackupCommand::Import { archive } => {
            let verification = backups::import(
                library,
                path,
                archive,
                overtone_core::fs::ProtectedRoots::global(),
            )?;
            out.emit(&verification, || println!("Imported {}", archive.display()));
        }
        BackupCommand::VerifyArchive { .. } | BackupCommand::Restore { .. } => {
            unreachable!("handled without opening the library")
        }
    }
    Ok(())
}
