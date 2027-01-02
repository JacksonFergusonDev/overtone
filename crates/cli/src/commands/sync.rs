use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use overtone_core::CoreError;
use overtone_core::dj_write::{self, InterruptedWrite};
use overtone_core::fs::{FsError, ProtectedRoots};
use overtone_core::library::{Library, SyncRun, SyncStatus};
use overtone_core::model::DjApp;
use overtone_core::rekordbox_db::{self, RekordboxTagAction};
use overtone_core::restore::{self, BackupRef, RestoreAction, RestorePlan, SyncBackup};
use overtone_core::sync::{self, FileAction, SeratoKeptOrder, SeratoSyncPlan, SmartCrateSummary};
use overtone_core::traktor;
use serde::Serialize;

use super::blocks;
use crate::output::{Output, or_blank, table};

#[derive(Debug, Subcommand)]
pub enum SyncCommand {
    /// Write vibes as Serato crates under a top-level "Overtone" crate.
    Serato(SeratoArgs),
    /// Put a block's tracks in the order you gave its crate in Serato. Serato
    /// may stay open, and no crate is written.
    SeratoUseOrder(SeratoUseOrderArgs),
    /// List Serato smart crates and their rules. Read-only: Overtone never
    /// changes smart crates.
    SeratoSmartCrates(SeratoSmartArgs),
    /// Write vibes as a Rekordbox XML file under an "Overtone" playlist folder.
    Rekordbox(RekordboxArgs),
    /// Write vibes as Traktor playlists under an "Overtone" folder in collection.nml.
    Traktor(TraktorArgs),
    /// Write vibes as My Tags in an "Overtone" category of Rekordbox's master.db.
    /// Rekordbox must be closed; master.db is backed up first.
    RekordboxTags(RekordboxTagsArgs),
    /// List past syncs and the backups made before them.
    History(HistoryArgs),
    /// Put back the files a sync replaced, from the backup made before it.
    /// Only shows what would change unless you add --write.
    Restore(RestoreArgs),
    /// List syncs and restores that stopped partway, such as when the
    /// computer lost power, and finish or undo them with --write.
    Recover(RecoverArgs),
}

#[derive(Debug, Args)]
pub struct HistoryArgs {
    /// Show this many of the most recent syncs.
    #[arg(long, default_value_t = 20)]
    limit: u32,
}

#[derive(Debug, Args)]
pub struct RestoreArgs {
    /// The ID of a sync from `sync history`, or the path of a backup folder.
    #[arg(value_name = "ID|PATH")]
    backup: String,
    /// Restore the files. Without it, only previews.
    #[arg(long)]
    write: bool,
}

#[derive(Debug, Args)]
pub struct RecoverArgs {
    /// Finish or undo them. Without it, only lists them.
    #[arg(long)]
    write: bool,
    /// Stop tracking this one and keep the files as they are now.
    #[arg(long, value_name = "ID", conflicts_with = "write")]
    keep: Option<String>,
}

impl SyncCommand {
    /// Whether this writes to DJ software's files.
    fn writes(&self) -> bool {
        match self {
            Self::Serato(args) => !args.dry_run,
            Self::Rekordbox(args) => !args.dry_run,
            Self::Traktor(args) => !args.dry_run,
            Self::RekordboxTags(args) => !args.dry_run,
            Self::Restore(args) => args.write,
            Self::SeratoUseOrder(_)
            | Self::SeratoSmartCrates(_)
            | Self::History(_)
            | Self::Recover(_) => false,
        }
    }

    /// Whether it sends vibes to DJ software, or previews that.
    fn syncs(&self) -> bool {
        matches!(
            self,
            Self::Serato(_) | Self::Rekordbox(_) | Self::Traktor(_) | Self::RekordboxTags(_)
        )
    }
}

#[derive(Debug, Args)]
pub struct TraktorArgs {
    /// Show what would change without writing anything.
    #[arg(long)]
    dry_run: bool,
    /// Sync this collection.nml instead of the one in ~/Documents/Native Instruments.
    #[arg(long, value_name = "PATH")]
    collection: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct RekordboxTagsArgs {
    /// Show what would change without writing anything.
    #[arg(long)]
    dry_run: bool,
    /// Use this master.db instead of ~/Library/Pioneer/rekordbox/master.db.
    #[arg(long, value_name = "PATH")]
    db: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct RekordboxArgs {
    /// Show what would change without writing anything.
    #[arg(long)]
    dry_run: bool,
    /// Write the XML here instead of `rekordbox.xml` in Overtone's data folder.
    #[arg(long, value_name = "PATH")]
    out: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct SeratoArgs {
    /// Show what would change without writing anything to Serato. Overtone
    /// still notes which block crates already match their block.
    #[arg(long)]
    dry_run: bool,
    /// Sync into this `_Serato_` folder instead of each volume's own.
    #[arg(long, value_name = "PATH")]
    serato_dir: Option<PathBuf>,
    /// Write Overtone's order over the one you gave this block's crate in
    /// Serato. Repeat for more blocks.
    #[arg(long, value_name = "BLOCK")]
    keep_overtone_order: Vec<String>,
}

#[derive(Debug, Args)]
pub struct SeratoUseOrderArgs {
    /// The block's name.
    block: String,
    /// The `_Serato_` folder with the order, if more than one has a new one.
    #[arg(long, value_name = "PATH")]
    serato_dir: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct SeratoSmartArgs {
    /// Read smart crates from this `_Serato_` folder instead of ~/Music/_Serato_.
    #[arg(long, value_name = "PATH")]
    serato_dir: Option<PathBuf>,
}

pub fn run(library: &Library, command: &SyncCommand, out: &Output) -> Result<(), CoreError> {
    if !out.is_json() && command.syncs() {
        warn_about_imports(library)?;
    }
    if command.syncs()
        || matches!(
            command,
            SyncCommand::Restore(_) | SyncCommand::SeratoUseOrder(_)
        )
    {
        settle_interrupted(library, command.writes(), out)?;
    }
    match command {
        SyncCommand::Serato(args) => serato(library, args, out),
        SyncCommand::SeratoUseOrder(args) => serato_use_order(library, args, out),
        SyncCommand::SeratoSmartCrates(args) => serato_smart_crates(args, out),
        SyncCommand::Rekordbox(args) => rekordbox(library, args, out),
        SyncCommand::Traktor(args) => traktor_sync(library, args, out),
        SyncCommand::RekordboxTags(args) => rekordbox_tags(library, args, out),
        SyncCommand::History(args) => history(library, args, out),
        SyncCommand::Restore(args) => restore(library, args, out),
        SyncCommand::Recover(args) => recover(library, args, out),
    }
}

/// Before writing, finishes or undoes syncs that stopped partway, so that
/// the plan is made from settled files. A preview only mentions them.
fn settle_interrupted(library: &Library, write: bool, out: &Output) -> Result<(), CoreError> {
    let found = if write {
        dj_write::recover(library, ProtectedRoots::global())?
    } else {
        match dj_write::interrupted_writes(library) {
            Err(CoreError::Fs(FsError::Busy)) => {
                eprintln!(
                    "Note: another Overtone is syncing right now, so this preview may be out of date soon."
                );
                return Ok(());
            }
            found => found?,
        }
    };
    if !out.is_json() {
        for interrupted in &found {
            eprintln!("Note: {}", interrupted.message);
        }
        if !write && !found.is_empty() {
            eprintln!("Run `overtone-cli sync recover` to see what to do.");
        }
    }
    Ok(())
}

fn app_name(app: Option<DjApp>) -> &'static str {
    app.map_or("", DjApp::display_name)
}

fn when(millis: Option<i64>) -> String {
    let Some(millis) = millis.and_then(|millis| u64::try_from(millis).ok()) else {
        return String::new();
    };
    let name = overtone_core::fs::timestamp_folder_name(
        std::time::UNIX_EPOCH + std::time::Duration::from_millis(millis),
    );
    // 2026-01-02_03-04-05.678
    format!("{} {}", &name[..10], name[11..16].replace('-', ":"))
}

#[allow(
    clippy::cast_precision_loss,
    reason = "a size shown with one decimal doesn't need every byte"
)]
fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.1} KB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// A sync in the history and its backup, for `--json`.
#[derive(Serialize)]
struct HistoryEntry {
    #[serde(flatten)]
    run: SyncRun,
    /// `null` for a sync without a backup.
    backup: Option<SyncBackup>,
}

fn history(library: &Library, args: &HistoryArgs, out: &Output) -> Result<(), CoreError> {
    let mut backups = restore::sync_backups(library, args.limit)?;
    let entries: Vec<HistoryEntry> = library
        .sync_runs(args.limit)?
        .into_iter()
        .map(|run| HistoryEntry {
            backup: backups
                .iter()
                .position(|backup| backup.run_id == run.id)
                .map(|at| backups.swap_remove(at)),
            run,
        })
        .collect();
    out.emit(&entries, || {
        if entries.is_empty() {
            println!("Nothing synced yet.");
            return;
        }
        let mut t = table(&["ID", "When (UTC)", "App", "Synced to", "Result", "Backup"]);
        for HistoryEntry { run, backup } in &entries {
            let is_restore = backup.as_ref().is_some_and(|backup| backup.is_restore);
            let result = match run.status {
                SyncStatus::Running => "not finished",
                SyncStatus::Succeeded if is_restore => "restored",
                SyncStatus::Succeeded => "synced",
                SyncStatus::Failed => "failed",
            };
            t.add_row(vec![
                run.id.to_string(),
                when(Some(run.started_at)),
                app_name(Some(run.app)).to_owned(),
                run.target.clone(),
                result.to_owned(),
                match backup.as_ref().map(|backup| backup.size_bytes) {
                    None => String::new(),
                    Some(None) => "missing".to_owned(),
                    Some(Some(bytes)) => size(bytes),
                },
            ]);
        }
        println!("{t}");
        println!("Preview putting one back with `overtone-cli sync restore <ID>`.");
    });
    Ok(())
}

fn restore(library: &Library, args: &RestoreArgs, out: &Output) -> Result<(), CoreError> {
    let backup = match args.backup.parse() {
        Ok(id) => BackupRef::Run(id),
        Err(_) => BackupRef::Path(PathBuf::from(&args.backup)),
    };
    if !args.write {
        let plan = restore::plan_restore(library, &backup)?;
        out.emit(&plan, || print_restore_plan(&plan));
        return Ok(());
    }
    let report = restore::apply_restore(library, &backup, None, ProtectedRoots::global())?;
    out.emit(&report, || {
        println!("{}", report.target);
        if !report.changed {
            println!("  Already the same as the backup. Nothing was written.");
            return;
        }
        println!("  Restored from {}", report.restored_from);
        if let Some(backup) = &report.backup_path {
            println!("  Backup of what it replaced: {backup}");
            println!("  To undo, restore that folder or its ID from `overtone-cli sync history`.");
        }
    });
    Ok(())
}

fn print_restore_plan(plan: &RestorePlan) {
    println!("{}", plan.target);
    println!(
        "  Backup from {} UTC ({}): {}",
        when(plan.made_at),
        size(plan.size_bytes),
        plan.backup_path
    );
    if !plan.changed {
        println!("  Already the same as the backup.");
        return;
    }
    if plan.changes.is_empty() {
        println!("  Overtone's own crates, tags, and playlists stay the same.");
    } else {
        let mut t = table(&["Overtone's", "Change", "Tracks now", "Tracks after"]);
        for change in &plan.changes {
            t.add_row(vec![
                change.name.clone(),
                match change.action {
                    RestoreAction::BringBack => "bring back",
                    RestoreAction::Replace => "change back",
                    RestoreAction::Remove => "remove",
                }
                .to_owned(),
                or_blank(change.tracks_now),
                or_blank(change.tracks_after),
            ]);
        }
        println!("{t}");
    }
    if !plan.lost.is_empty() {
        println!("  You would lose these changes made since the backup:");
        for lost in &plan.lost {
            println!("    {lost}");
        }
    }
    if plan.lost_unknown {
        println!(
            "  Overtone can't tell whether the files changed since that sync, because this backup doesn't say how it left them. Any changes would be lost."
        );
    }
    for note in &plan.notes {
        println!("  {note}");
    }
    if plan.app_running {
        println!("  Quit {} before restoring.", plan.app.display_name());
    }
    println!("Nothing was written. Add --write to restore.");
}

fn recover(library: &Library, args: &RecoverArgs, out: &Output) -> Result<(), CoreError> {
    if let Some(id) = &args.keep {
        dj_write::keep_current(library, ProtectedRoots::global(), id)?;
        out.emit(&serde_json::json!({ "kept": id }), || {
            println!("Kept the files as they are now.");
        });
        return Ok(());
    }
    let found = if args.write {
        dj_write::recover(library, ProtectedRoots::global())?
    } else {
        dj_write::interrupted_writes(library)?
    };
    out.emit(&found, || {
        if found.is_empty() {
            println!("No sync or restore stopped partway.");
            return;
        }
        for interrupted in &found {
            println!("{}: {}", app_name(interrupted.app), interrupted.message);
            if let Some(backup) = &interrupted.backup_path {
                println!("  Backup from before it: {backup}");
            }
            if let Some(steps) = next_steps(interrupted) {
                println!("{steps}");
            }
        }
        if !args.write {
            println!("Nothing was written. Add --write to finish or undo them.");
        }
    });
    if args.write {
        let settled = found.iter().filter(|found| found.state.is_settled());
        let settled = settled.count();
        out.finish_batch(settled, found.len() - settled);
    }
    Ok(())
}

/// The commands that settle an interrupted write that needs you.
fn next_steps(write: &InterruptedWrite) -> Option<String> {
    let keep = format!("overtone-cli sync recover --keep {}", write.id);
    if write.damaged {
        let backup = match (write.run_id, &write.backup_path) {
            (Some(id), _) => id.to_string(),
            (None, Some(path)) => format!("\"{path}\""),
            (None, None) => return None,
        };
        return Some(format!(
            "  To restore the backup, quit Rekordbox and run these two commands:\n    {keep}\n    overtone-cli sync restore {backup} --write"
        ));
    }
    (!write.state.is_settled()).then(|| format!("  To keep the files as they are now: {keep}"))
}

/// Warns, on stderr, about tracks in vibes that DJ apps may refuse to
/// import. Syncing still goes ahead: the DJ decides.
fn warn_about_imports(library: &Library) -> Result<(), CoreError> {
    let checks = overtone_core::import_check::sync_preflight(library)?;
    let problems = checks.iter().filter(|c| c.has_problems()).count();
    if problems > 0 {
        eprintln!(
            "Warning: {problems} track(s) in your vibes may not import (wrong extension, truncation, or broken tags). See `overtone-cli ls --import-problems`; `overtone-cli repair` fixes some."
        );
    }
    Ok(())
}

fn rekordbox_tags(
    library: &Library,
    args: &RekordboxTagsArgs,
    out: &Output,
) -> Result<(), CoreError> {
    if args.dry_run {
        let plan = rekordbox_db::plan_rekordbox_tags(library, args.db.as_deref())?;
        out.emit(&plan, || {
            println!("{}", plan.db_path.display());
            if plan.create_category {
                println!("  Would create the Overtone My Tag category.");
            }
            let changes: Vec<_> = plan
                .tags
                .iter()
                .filter(|t| t.action != RekordboxTagAction::Unchanged)
                .collect();
            if changes.is_empty() {
                println!("  Up to date.");
            } else {
                let mut t = table(&["My Tag", "Change", "Tracks"]);
                for tag in changes {
                    let change = match tag.action {
                        RekordboxTagAction::Create => "create".to_string(),
                        RekordboxTagAction::Update => format!("+{} / -{}", tag.added, tag.removed),
                        RekordboxTagAction::Delete => "delete".to_string(),
                        RekordboxTagAction::Unchanged => String::new(),
                    };
                    t.add_row(vec![tag.name.clone(), change, tag.track_count.to_string()]);
                }
                println!("{t}");
            }
            print_rekordbox_skipped(plan.skipped_tracks.len());
            if plan.rekordbox_running || plan.agent_running {
                println!("  Quit Rekordbox and rekordboxAgent before syncing.");
            }
            println!("Dry run: nothing was written.");
        });
        return Ok(());
    }
    let report =
        rekordbox_db::apply_rekordbox_tags(library, args.db.as_deref(), ProtectedRoots::global())?;
    out.emit(&report, || {
        println!("{}", report.db_path.display());
        if report.changed {
            println!(
                "  {} tag(s) created, {} deleted, {} track(s) added, {} removed.",
                report.created_tags.len(),
                report.deleted_tags.len(),
                report.added,
                report.removed
            );
        } else {
            println!("  Already up to date.");
        }
        print_rekordbox_skipped(report.skipped_tracks.len());
        if let Some(backup) = &report.backup_dir {
            println!("  Backup of the replaced database: {}", backup.display());
        }
    });
    Ok(())
}

fn print_rekordbox_skipped(count: usize) {
    if count > 0 {
        println!(
            "  {count} track(s) aren't in Rekordbox's collection and were skipped; import them in Rekordbox to tag them."
        );
    }
}

fn serato(library: &Library, args: &SeratoArgs, out: &Output) -> Result<(), CoreError> {
    let keep = args
        .keep_overtone_order
        .iter()
        .map(|name| {
            Ok(SeratoKeptOrder {
                block_id: blocks::find(library, name)?.id,
                serato_dir: None,
                seen: None,
            })
        })
        .collect::<Result<Vec<_>, CoreError>>()?;
    let plans = sync::plan_serato_keeping(library, args.serato_dir.as_deref(), &keep)?;
    if args.dry_run {
        out.emit(&plans, || print_plans(&plans, args.serato_dir.as_deref()));
        return Ok(());
    }
    let report = sync::apply_serato(library, &plans, ProtectedRoots::global())?;
    out.emit(&report, || {
        for folder in &report.folders {
            let r = &folder.report;
            println!(
                "{}: {} created, {} updated, {} deleted, {} unchanged",
                folder.serato_dir.display(),
                r.created.len(),
                r.updated.len(),
                r.deleted.len(),
                r.unchanged
            );
            if let Some(backup) = &r.backup_dir {
                println!("  Backup of replaced files: {}", backup.display());
            }
        }
        for plan in &plans {
            print_reorders(plan, args.serato_dir.as_deref());
        }
        println!("Restart Serato DJ to see the changes.");
    });
    Ok(())
}

fn serato_use_order(
    library: &Library,
    args: &SeratoUseOrderArgs,
    out: &Output,
) -> Result<(), CoreError> {
    let block = blocks::find(library, &args.block)?.id;
    let plans = sync::plan_serato(library, args.serato_dir.as_deref())?;
    let block = sync::take_serato_order(library, &plans, block, None, None)?;
    out.emit(&block, || {
        println!("Block {} now has Serato's order.", block.name);
    });
    Ok(())
}

/// Says which block crates have an order of their own in Serato, and what to
/// do about the ones left alone. `serato_dir` is the one given, which the
/// suggested commands need too.
fn print_reorders(plan: &SeratoSyncPlan, serato_dir: Option<&Path>) {
    let folder = serato_dir.map_or_else(String::new, |dir| {
        format!(" --serato-dir {}", quoted(&dir.display().to_string()))
    });
    for reorder in plan.reorders.iter().filter(|r| !r.keep_overtone) {
        let both = if reorder.block_changed {
            " (the block changed in Overtone too)"
        } else {
            ""
        };
        println!("  Reordered in Serato: {}{both}", reorder.name);
        for (number, path) in reorder.tracks.iter().enumerate() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            println!("    {}. {name}", number + 1);
        }
        let name = quoted(&reorder.name);
        println!(
            "    Its crate is left as it is. Use that order with `overtone-cli sync serato-use-order {name}{folder}`, or replace it with `overtone-cli sync serato --keep-overtone-order {name}{folder}`."
        );
    }
}

/// `text` as one word in a shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn serato_smart_crates(args: &SeratoSmartArgs, out: &Output) -> Result<(), CoreError> {
    let (dir, smart_crates) = sync::read_serato_smart_crates(args.serato_dir.as_deref())?;
    out.emit(&smart_crates, || {
        println!("{}", dir.display());
        if smart_crates.is_empty() {
            println!("  No smart crates.");
        }
        print_smart_crates(&smart_crates, true);
    });
    Ok(())
}

/// Prints smart crates as read-only context. With `rules`, one line per rule.
fn print_smart_crates(smart_crates: &[SmartCrateSummary], rules: bool) {
    if smart_crates.is_empty() {
        return;
    }
    println!("  Smart crates (read-only, Overtone never changes them):");
    for smart in smart_crates {
        let mode = match smart.match_all {
            Some(true) => "all rules",
            Some(false) => "any rule",
            None => "unknown match mode",
        };
        println!(
            "    {}: {} rule(s), {mode}, {} track(s) when last saved",
            smart.name,
            smart.rules.len(),
            smart.track_count
        );
        if rules {
            for rule in &smart.rules {
                println!("      {}", rule.describe());
            }
        }
        for issue in &smart.issues {
            println!("      couldn't read: {issue}");
        }
    }
}

const IMPORT_HINT: &str = "In Rekordbox, open Preferences > Advanced > Database, set rekordbox xml > Imported Library to this file, then open the rekordbox xml view in the sidebar to import the playlists.";

fn rekordbox(library: &Library, args: &RekordboxArgs, out: &Output) -> Result<(), CoreError> {
    if args.dry_run {
        let plan = sync::plan_rekordbox_export(library, args.out.as_deref())?;
        out.emit(&plan, || {
            println!("{}", plan.path.display());
            println!(
                "  {} track(s) in {} playlist(s).",
                plan.track_count, plan.playlist_count
            );
            if plan.changed {
                println!(
                    "  Would {} the file.",
                    if plan.exists { "update" } else { "create" }
                );
            } else {
                println!("  Up to date.");
            }
            if !plan.playlists.is_empty() {
                let mut t = table(&["Playlist", "Tracks"]);
                for playlist in &plan.playlists {
                    t.add_row(vec![
                        playlist.path.join(" / "),
                        playlist.track_count.to_string(),
                    ]);
                }
                println!("{t}");
            }
            println!("Dry run: nothing was written.");
        });
        return Ok(());
    }
    let report =
        sync::export_rekordbox_xml(library, args.out.as_deref(), ProtectedRoots::global())?;
    out.emit(&report, || {
        println!("{}", report.path.display());
        println!(
            "  {} track(s) in {} playlist(s). {}",
            report.track_count,
            report.playlist_count,
            if report.changed {
                "Written."
            } else {
                "Already up to date."
            }
        );
        if let Some(backup) = &report.backup_path {
            println!("  Backup of the replaced file: {}", backup.display());
        }
        if report.rekordbox_running {
            println!("  Rekordbox is running: import the file again to see the changes.");
        }
        println!("{IMPORT_HINT}");
    });
    Ok(())
}

fn print_traktor_skipped(skipped: &[traktor::TraktorSkippedTrack]) {
    if skipped.is_empty() {
        return;
    }
    println!(
        "  {} track(s) aren't in Traktor's collection and were left out. Add them in Traktor, then sync again:",
        skipped.len()
    );
    for track in skipped {
        println!("    {}", track.path);
    }
}

fn traktor_sync(library: &Library, args: &TraktorArgs, out: &Output) -> Result<(), CoreError> {
    if args.dry_run {
        let plan = traktor::plan_traktor_sync(library, args.collection.as_deref())?;
        out.emit(&plan, || {
            println!("{}", plan.collection.display());
            println!(
                "  {} track(s) in {} playlist(s).",
                plan.track_count,
                plan.playlists.len()
            );
            if plan.changed {
                let change = match (plan.has_existing_folder, plan.playlists.is_empty()) {
                    (true, true) => "remove",
                    (true, false) => "update",
                    (false, _) => "add",
                };
                println!("  Would {change} the Overtone folder.");
            } else {
                println!("  Up to date.");
            }
            if !plan.playlists.is_empty() {
                let mut t = table(&["Playlist", "Tracks"]);
                for playlist in &plan.playlists {
                    t.add_row(vec![
                        playlist.path.join(" / "),
                        playlist.track_count.to_string(),
                    ]);
                }
                println!("{t}");
            }
            print_traktor_skipped(&plan.skipped_tracks);
            println!("Dry run: nothing was written.");
        });
        return Ok(());
    }
    let report = traktor::apply_traktor_sync(
        library,
        args.collection.as_deref(),
        ProtectedRoots::global(),
    )?;
    out.emit(&report, || {
        println!("{}", report.collection.display());
        println!(
            "  {} track(s) in {} playlist(s). {}",
            report.track_count,
            report.playlist_count,
            if report.changed {
                "Written."
            } else {
                "Already up to date."
            }
        );
        if let Some(backup) = &report.backup_path {
            println!("  Backup of the previous collection: {}", backup.display());
        }
        print_traktor_skipped(&report.skipped_tracks);
        println!("Open Traktor to see the playlists in the Overtone folder.");
    });
    Ok(())
}

fn print_plans(plans: &[SeratoSyncPlan], serato_dir: Option<&Path>) {
    for plan in plans {
        println!("{}", plan.serato_dir.display());
        let changes: Vec<_> = plan
            .files
            .iter()
            .filter(|f| f.action != FileAction::Unchanged)
            .collect();
        if changes.is_empty() {
            println!("  Up to date.");
        } else {
            let mut t = table(&["Crate", "Change", "Tracks"]);
            for file in changes {
                let change = match file.action {
                    FileAction::Create { .. } => "create".to_string(),
                    FileAction::Update {
                        added,
                        removed,
                        reordered,
                    } => {
                        let order = if reordered { ", new order" } else { "" };
                        format!("+{added} / -{removed}{order}")
                    }
                    FileAction::Delete { .. } => "delete".to_string(),
                    FileAction::Held => "left as Serato has it".to_string(),
                    FileAction::Unchanged => String::new(),
                };
                t.add_row(vec![
                    file.filename
                        .trim_end_matches(".crate")
                        .replace("%%", " / "),
                    change,
                    file.track_count.to_string(),
                ]);
            }
            println!("{t}");
        }
        print_reorders(plan, serato_dir);
        print_smart_crates(&plan.smart_crates, false);
        for warning in &plan.warnings {
            println!("  note: {warning}");
        }
        if !plan.skipped_tracks.is_empty() {
            println!(
                "  {} track(s) live on another drive and sync to that drive's _Serato_ folder.",
                plan.skipped_tracks.len()
            );
        }
    }
    println!("Dry run: nothing was written.");
}

#[cfg(test)]
mod tests {
    use overtone_core::dj_write::InterruptedState;

    use super::*;

    #[test]
    fn a_damaged_database_comes_with_the_commands_that_restore_it() {
        let mut write = InterruptedWrite {
            id: "42".to_owned(),
            app: Some(DjApp::Rekordbox),
            target: "/rekordbox/master.db".to_owned(),
            started_at: None,
            restoring: false,
            state: InterruptedState::NeedsDecision,
            message: String::new(),
            backup_path: Some("/my backups/1".to_owned()),
            run_id: Some(7),
            damaged: true,
        };
        let steps = next_steps(&write).expect("steps");
        assert!(steps.contains("sync recover --keep 42\n"), "{steps}");
        assert!(steps.contains("sync restore 7 --write"), "{steps}");
        write.run_id = None;
        let steps = next_steps(&write).expect("steps");
        assert!(steps.contains("sync restore \"/my backups/1\" --write"));
        write.damaged = false;
        let steps = next_steps(&write).expect("steps");
        assert!(!steps.contains("sync restore"), "{steps}");
        write.state = InterruptedState::Undone;
        assert_eq!(next_steps(&write), None);
    }
}
