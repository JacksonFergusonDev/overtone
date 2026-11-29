use std::collections::HashMap;

use clap::Args;
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use overtone_core::CoreError;
use overtone_core::duplicates::{DuplicateKind, find};
use overtone_core::library::Library;

use crate::output::Output;

#[derive(Debug, Args)]
pub struct DuplicatesArgs {
    /// List matching encoded audio only, without decoding tracks.
    #[arg(long)]
    exact: bool,
}

pub fn run(library: &Library, args: &DuplicatesArgs, out: &Output) -> Result<(), CoreError> {
    let tracks = library.tracks()?;
    let bar = if out.is_json() {
        ProgressBar::hidden()
    } else {
        ProgressBar::with_draw_target(Some(0), ProgressDrawTarget::stderr())
    };
    bar.set_style(
        ProgressStyle::with_template("Comparing candidate groups {wide_bar} {pos}/{len} {eta}")
            .expect("valid template"),
    );
    let report = find(&tracks, args.exact, None, |progress| {
        bar.set_length(progress.total as u64);
        bar.set_position(progress.done as u64);
    });
    bar.finish_and_clear();
    out.emit(&report, || {
        let paths: HashMap<_, _> = tracks.iter().map(|track| (track.id, &track.path)).collect();
        println!(
            "{} matching pair(s), {} acoustic comparison(s)",
            report.pairs.len(),
            report.compared
        );
        for pair in &report.pairs {
            let label = match pair.kind {
                DuplicateKind::MatchingPayload => "Matching encoded audio",
                DuplicateKind::SameRecording => "Likely same recording",
                DuplicateKind::PossibleExtendedEdit => "Possible extended edit",
            };
            println!("  {label} (tracks {} and {})", pair.first.0, pair.second.0);
            for id in [pair.first, pair.second] {
                if let Some(path) = paths.get(&id) {
                    println!("    {path}");
                }
            }
        }
        for failure in &report.failed {
            eprintln!("  Couldn't check {}: {}", failure.path, failure.reason);
        }
    });
    Ok(())
}
