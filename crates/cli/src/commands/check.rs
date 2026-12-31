use std::path::PathBuf;
use std::sync::Mutex;

use clap::Args;
use comfy_table::Cell;
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use overtone_core::CoreError;
use overtone_core::audit::DEFAULT_AUDIT_THREADS;
use overtone_core::check::{self, CheckOptions, CheckPhase, CheckProgress, CheckedFile};
use overtone_core::model::QualityVerdict;

use crate::output::{Output, table};

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Files, folders, or archives (.zip, .7z) to check without
    /// importing into your library.
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    /// Tracks to analyze at once. More is faster but heats a fanless Mac.
    #[arg(long, default_value_t = DEFAULT_AUDIT_THREADS)]
    threads: usize,
    /// Only list flagged tracks (warning, suspect, inconclusive, unchecked)
    /// in the table output. JSON output always includes every track.
    #[arg(long)]
    flagged_only: bool,
}

pub fn run(args: &CheckArgs, out: &Output) -> Result<(), CoreError> {
    let bar = if out.is_json() {
        ProgressBar::hidden()
    } else {
        ProgressBar::with_draw_target(None, ProgressDrawTarget::stderr())
    };
    let spinner_style = ProgressStyle::with_template("{spinner} {msg}").expect("valid template");
    let analyze_style = ProgressStyle::with_template("Checking {wide_bar} {pos}/{len} {eta} {msg}")
        .expect("valid template");
    bar.set_style(spinner_style.clone());
    bar.set_message("Discovering files…");
    let bar = Mutex::new(bar);

    let on_progress = |progress: CheckProgress| {
        let Ok(bar) = bar.lock() else {
            return;
        };
        match progress.phase {
            CheckPhase::Discovering => {
                bar.set_style(spinner_style.clone());
                let msg = progress
                    .current
                    .map_or_else(|| "Discovering files…".into(), |c| format!("Scanning {c}"));
                bar.set_message(msg);
                bar.tick();
            }
            CheckPhase::Extracting => {
                bar.set_style(spinner_style.clone());
                let msg = progress.current.map_or_else(
                    || "Extracting archive…".into(),
                    |c| format!("Extracting {c}"),
                );
                bar.set_message(msg);
                bar.tick();
            }
            CheckPhase::Analyzing => {
                if bar.length() != Some(u64::from(progress.total)) {
                    bar.set_style(analyze_style.clone());
                    bar.set_length(u64::from(progress.total));
                }
                bar.set_position(u64::from(progress.done));
                if let Some(current) = progress.current {
                    bar.set_message(current);
                }
            }
        }
    };

    let options = CheckOptions {
        threads: args.threads.max(1),
        ..CheckOptions::default()
    };
    let outcome = check::check_paths_with(&args.paths, &options, &on_progress)?;
    if let Ok(bar) = bar.lock() {
        bar.finish_and_clear();
    }

    let report = outcome.report;
    out.emit(&report, || {
        let shown: Vec<&CheckedFile> = report
            .items
            .iter()
            .filter(|item| !args.flagged_only || item.report.verdict != QualityVerdict::Pass)
            .collect();

        if !shown.is_empty() {
            let mut table = table(&["Verdict", "File", "Audio", "Cutoff", "Reason"]);

            for item in shown {
                table.add_row(vec![
                    Cell::new(item.report.verdict.as_str()),
                    Cell::new(&item.display_path),
                    Cell::new(format_audio(item)),
                    Cell::new(format_cutoff(item)),
                    Cell::new(item.report.reason.as_deref().unwrap_or("")),
                ]);
            }
            println!("{table}");
        }

        let v = &report.verdicts;
        println!(
            "Checked {} file(s) in {:.1} s: {} pass, {} warning, {} suspect, {} inconclusive, {} couldn't be read",
            report.analyzed,
            report.elapsed_ms as f64 / 1000.0,
            v.pass,
            v.warning,
            v.suspect,
            v.inconclusive,
            v.unchecked
        );
        if report.decoded_with_ffmpeg > 0 {
            println!(
                "{} file(s) were decoded with ffmpeg because Overtone's own decoder couldn't read them",
                report.decoded_with_ffmpeg
            );
        }
        if !report.ffmpeg_available && v.unchecked > 0 {
            if let Err(err) = overtone_core::ffmpeg::Ffmpeg::locate() {
                println!(
                    "Couldn't analyze files Overtone's own decoder can't read: {err}"
                );
            } else {
                println!(
                    "Install ffmpeg {} or newer (`brew install ffmpeg`) or set {} to analyze files Overtone's own decoder can't read",
                    overtone_core::ffmpeg::MIN_MAJOR_VERSION,
                    overtone_core::ffmpeg::ENV_VAR,
                );
            }
        }
        for failure in &report.failures {
            eprintln!("Skipped {}: {}", failure.path, failure.reason);
        }
    });
    let unreadable = report.verdicts.unchecked as usize;
    out.finish_batch(
        report.items.len() - unreadable,
        report.failures.len() + unreadable,
    );
    Ok(())
}

fn format_audio(item: &CheckedFile) -> String {
    let mut parts = Vec::new();
    if let Some(fmt) = item.format {
        parts.push(fmt.as_str().to_uppercase());
    }
    if let Some(sr) = item.sample_rate_hz {
        if sr.is_multiple_of(1000) {
            parts.push(format!("{} kHz", sr / 1000));
        } else {
            parts.push(format!("{:.1} kHz", f64::from(sr) / 1000.0));
        }
    }
    if let Some(bits) = item.bits_per_sample {
        parts.push(format!("{bits}-bit"));
    } else if let Some(kbps) = item.bitrate_kbps {
        parts.push(format!("{kbps} kbps"));
    }
    parts.join(" · ")
}

fn format_cutoff(item: &CheckedFile) -> String {
    item.report
        .cutoff_hz
        .map_or_else(|| "—".into(), |hz| format!("{:.1} kHz", hz / 1000.0))
}
