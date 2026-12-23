use clap::Args;
use overtone_core::CoreError;
use overtone_core::fs::ProtectedRoots;
use overtone_core::import_check::repair_tracks;
use overtone_core::library::Library;
use overtone_core::model::TrackId;

use super::resolve_track;
use crate::output::Output;

#[derive(Debug, Args)]
pub struct RepairArgs {
    /// Tracks to repair (ids or paths). Without any, every track whose
    /// import check found something repairable.
    tracks: Vec<String>,
    /// Write the repaired copies. Without it, only previews.
    #[arg(long)]
    write: bool,
}

pub fn run(library: &mut Library, args: &RepairArgs, out: &Output) -> Result<(), CoreError> {
    let ids: Vec<TrackId> = args
        .tracks
        .iter()
        .map(|t| resolve_track(library, t).map(|t| t.id))
        .collect::<Result<_, _>>()?;
    let ids = (!ids.is_empty()).then_some(ids);
    let report = repair_tracks(
        library,
        ids.as_deref(),
        args.write,
        ProtectedRoots::global(),
    )?;
    out.emit(&report, || {
        for plan in &report.planned {
            let fixes: Vec<&str> = plan.fixes.iter().map(|f| f.label()).collect();
            println!("{}", plan.source);
            println!("  -> {}", plan.output);
            println!("  Fixes: {}", fixes.join(", "));
            if !plan.dropped.is_empty() {
                println!("  Left out: {}", plan.dropped.join(", "));
            }
        }
        for skip in &report.skipped {
            println!("skipped track {}: {}", skip.track_id.0, skip.reason);
        }
        for failure in &report.failures {
            println!("FAILED track {}: {}", failure.track_id.0, failure.reason);
        }
        if report.written {
            println!(
                "Repaired and verified {} track(s): the audio is byte for byte the same. Originals are untouched and stay the tracks Overtone and your DJ software use; the copies wait for relocation.",
                report.repaired.len()
            );
        } else if report.planned.is_empty() {
            println!("Nothing to repair.");
        } else {
            println!(
                "Preview: {} track(s) would be repaired. Add --write to write the copies.",
                report.planned.len()
            );
        }
    });
    out.finish_batch(report.repaired.len(), report.failures.len());
    Ok(())
}
