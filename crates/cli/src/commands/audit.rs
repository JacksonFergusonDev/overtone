use std::path::PathBuf;
use std::sync::Mutex;

use clap::{Args, ValueEnum};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use overtone_audio::analysis::{ANALYZER_VERSION, AnalysisOptions, SpectrogramOptions, analyze};
use overtone_companion::{CompanionOp, outbox};
use overtone_core::CoreError;
use overtone_core::audit::{self, AuditOptions, AuditProgress, DEFAULT_AUDIT_THREADS};
use overtone_core::library::Library;
use overtone_core::model::{QualityVerdict, ReviewStatus, TrackId};

use super::resolve_track;
use crate::output::Output;

#[derive(Debug, Args)]
pub struct AuditArgs {
    /// Tracks to analyze (ids or paths). Without any, analyzes tracks that
    /// haven't been analyzed by this version of Overtone.
    tracks: Vec<String>,
    /// Reanalyze every track, not just pending ones.
    #[arg(long, conflicts_with = "tracks")]
    all: bool,
    /// Tracks to analyze at once. More is faster but heats a fanless Mac.
    #[arg(long, default_value_t = DEFAULT_AUDIT_THREADS)]
    threads: usize,
    /// Instead of the quality analysis, decode each file in full with
    /// ffmpeg and record any errors (corrupt frames, truncation). Without
    /// tracks, checks files not checked yet or changed since.
    #[arg(long)]
    integrity: bool,
}

pub fn audit(library: &mut Library, args: &AuditArgs, out: &Output) -> Result<(), CoreError> {
    if args.integrity {
        return integrity(library, args, out);
    }
    let ids: Vec<TrackId> = if args.all {
        library
            .tracks()?
            .into_iter()
            .filter(|t| t.missing_since.is_none())
            .map(|t| t.id)
            .collect()
    } else if args.tracks.is_empty() {
        audit::pending_ids(library)?
    } else {
        args.tracks
            .iter()
            .map(|s| resolve_track(library, s).map(|t| t.id))
            .collect::<Result<_, _>>()?
    };

    let bar = if out.is_json() {
        ProgressBar::hidden()
    } else {
        ProgressBar::with_draw_target(Some(ids.len() as u64), ProgressDrawTarget::stderr())
    };
    bar.set_style(
        ProgressStyle::with_template("Analyzing {wide_bar} {pos}/{len} {eta}")
            .expect("valid template"),
    );
    let bar = Mutex::new(bar);
    let on_progress = |progress: AuditProgress| {
        if let Ok(bar) = bar.lock() {
            bar.set_position(u64::from(progress.done));
        }
    };
    let options = AuditOptions {
        threads: args.threads.max(1),
        ..AuditOptions::default()
    };
    let report = audit::audit_tracks_with(library, &ids, options, &on_progress)?;
    if let Ok(bar) = bar.lock() {
        bar.finish_and_clear();
    }

    out.emit(&report, || {
        let v = &report.verdicts;
        println!(
            "Analyzed {} track(s) in {:.1} s: {} pass, {} warning, {} suspect, {} inconclusive, {} couldn't be read",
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
                "{} track(s) were decoded with ffmpeg because Overtone's own decoder couldn't read them",
                report.decoded_with_ffmpeg
            );
        }
        if !report.ffmpeg_available && v.unchecked > 0 {
            println!(
                "Install ffmpeg (`brew install ffmpeg`) to analyze files Overtone's own decoder can't read"
            );
        }
        if !report.flagged.is_empty() {
            println!(
                "{} flagged for review. Nothing was deleted or moved; listen and look with \
                 `overtone-cli ls --needs-review` and `overtone-cli spectrogram <id>`.",
                report.flagged.len()
            );
        }
    });
    Ok(())
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReviewChoice {
    /// You listened and looked: the flag was a false positive.
    Ok,
    /// Confirmed bad; you want a better copy. The file stays where it is.
    Replace,
    /// Forget your earlier review.
    Clear,
}

#[derive(Debug, Args)]
pub struct ReviewArgs {
    /// Track id or path.
    track: String,
    decision: ReviewChoice,
}

pub fn review(library: &Library, args: &ReviewArgs, out: &Output) -> Result<(), CoreError> {
    let track = resolve_track(library, &args.track)?;
    let status = match args.decision {
        ReviewChoice::Ok => ReviewStatus::VerifiedOk,
        ReviewChoice::Replace => ReviewStatus::ReplaceWanted,
        ReviewChoice::Clear => ReviewStatus::Unreviewed,
    };
    let updated = library.transaction(|library| {
        library.set_review(track.id, status)?;
        outbox::record_track_op(library, track.id, |remote_track_id| {
            CompanionOp::SetReview {
                remote_track_id,
                review: status,
            }
        })?;
        Ok::<_, CoreError>(library.track(track.id)?)
    })?;
    out.emit(&updated, || {
        println!(
            "Marked {} as {}",
            updated.path,
            status.as_str().replace('_', " ")
        );
    });
    Ok(())
}

#[derive(Debug, Args)]
pub struct SpectrogramArgs {
    /// Track id or path.
    track: String,
    /// Where to write the PNG. Defaults to `<track id>.png` in the current folder.
    #[arg(long, short)]
    out: Option<PathBuf>,
    /// Use a logarithmic frequency axis.
    #[arg(long)]
    log: bool,
}

pub fn spectrogram(
    library: &Library,
    args: &SpectrogramArgs,
    out: &Output,
) -> Result<(), CoreError> {
    let track = resolve_track(library, &args.track)?;
    let png = args
        .out
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("{}.png", track.id.0)));
    let mut options = SpectrogramOptions::new(png.clone());
    options.log_frequency = args.log;
    let path = std::path::Path::new(&track.path);
    let report = match track.quality {
        Some(report)
            if report.verdict != QualityVerdict::Unchecked
                && report.analyzer_version == ANALYZER_VERSION =>
        {
            audit::render_spectrogram(path, &options)?;
            report
        }
        _ => {
            let analysis = analyze(
                path,
                &AnalysisOptions {
                    spectrogram: Some(options),
                    fallback: overtone_core::ffmpeg::Ffmpeg::locate().ok(),
                    // Only the image and verdict are shown.
                    skip_loudness: true,
                    key: false,
                    model: true,
                },
            )?;
            analysis.report
        }
    };
    let payload = serde_json::json!({
        "track_id": track.id,
        "png": png,
        "report": report,
    });
    out.emit(&payload, || {
        println!("Wrote {}", png.display());
        if let Some(reason) = &report.reason {
            println!("{}: {reason}", report.verdict.as_str());
        }
    });
    Ok(())
}

fn integrity(library: &mut Library, args: &AuditArgs, out: &Output) -> Result<(), CoreError> {
    let ids: Vec<TrackId> = if args.all {
        library
            .tracks()?
            .into_iter()
            .filter(|t| t.missing_since.is_none())
            .map(|t| t.id)
            .collect()
    } else if args.tracks.is_empty() {
        library.tracks_needing_integrity_check()?
    } else {
        args.tracks
            .iter()
            .map(|s| resolve_track(library, s).map(|t| t.id))
            .collect::<Result<_, _>>()?
    };
    let bar = if out.is_json() {
        ProgressBar::hidden()
    } else {
        ProgressBar::with_draw_target(Some(ids.len() as u64), ProgressDrawTarget::stderr())
    };
    bar.set_style(
        ProgressStyle::with_template("Checking {wide_bar} {pos}/{len} {eta}")
            .expect("valid template"),
    );
    let bar = Mutex::new(bar);
    let options = overtone_core::integrity::IntegrityOptions {
        threads: args.threads.max(1),
        ..Default::default()
    };
    let report = overtone_core::integrity::check_tracks(library, &ids, &options, &|p| {
        if let Ok(bar) = bar.lock() {
            bar.set_position(u64::from(p.done));
        }
    })?;
    if let Ok(bar) = bar.lock() {
        bar.finish_and_clear();
    }
    out.emit(&report, || {
        println!(
            "Checked {} track(s) in {:.1} s with ffmpeg {}: {} with decode errors in the music, {} with harmless junk at the start or end",
            report.checked,
            report.elapsed_ms as f64 / 1000.0,
            report.ffmpeg_version,
            report.damaged.len(),
            report.edge_only
        );
        if report.unsupported > 0 {
            println!(
                "{} couldn't be checked, because this ffmpeg has no decoder for them",
                report.unsupported
            );
        }
        if report.skipped > 0 {
            println!(
                "{} couldn't be opened, such as files on an unplugged drive. The next check tries them again",
                report.skipped
            );
        }
        if !report.damaged.is_empty() {
            println!("List them with `overtone-cli ls --damaged`; `show <track>` has the details.");
        }
    });
    Ok(())
}
