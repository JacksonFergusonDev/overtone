//! `apple`: what Apple's on-device frameworks can do on this Mac, and
//! Music Understanding analysis of one file.

use std::path::PathBuf;
use std::sync::Mutex;

use clap::{Args, Subcommand, ValueEnum};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use overtone_core::CoreError;
use overtone_core::apple::{self, AnalyzeOptions, HelperError, MusicAnalysis};
use overtone_core::beat_cache::BeatDirs;
use overtone_core::library::Library;
use overtone_core::model::{Instrument, MusicMap, MusicalKey, SectionKind, TrackId};
use overtone_core::music_map;
use overtone_core::music_pass::{
    self, DEFAULT_SESSIONS, MusicPassOptions, MusicPassProgress, MusicPassStage,
};
use serde::Serialize;

use super::resolve_track;
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub enum AppleCommand {
    /// Show which Apple frameworks Overtone can use on this Mac (Music
    /// Understanding on macOS 27, Apple Intelligence on macOS 26).
    Status {
        /// Ask the helper again instead of using the cached answer.
        #[arg(long)]
        refresh: bool,
    },
    /// Analyze one audio file with Music Understanding (macOS 27): beats,
    /// tempo, key, labeled sections, instrument activity, and loudness.
    /// Only reads the file; nothing is saved. `--json` prints the raw
    /// analysis and, for a full analysis, Overtone's map built from it.
    Analyze {
        file: PathBuf,
        /// Run only these analyses (faster).
        #[arg(long, value_enum, value_delimiter = ',')]
        only: Vec<Analysis>,
    },
    /// Map library tracks with Apple Music Understanding (macOS 27+) or
    /// Overtone's cross-platform on-device models elsewhere, saving each map
    /// and summary in Overtone's database. Files are only read; nothing is
    /// written to tags or DJ apps.
    Map(MapArgs),
}

#[derive(Debug, Args)]
pub struct MapArgs {
    /// Tracks to map (ids or paths). Without any, maps tracks with no
    /// current map.
    tracks: Vec<String>,
    /// Helper processes to run at once.
    #[arg(long, default_value_t = DEFAULT_SESSIONS)]
    sessions: usize,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Analysis {
    Rhythm,
    Key,
    Structure,
    Instruments,
    Loudness,
    Pace,
}

impl From<Analysis> for apple::music::Analysis {
    fn from(value: Analysis) -> Self {
        match value {
            Analysis::Rhythm => Self::Rhythm,
            Analysis::Key => Self::Key,
            Analysis::Structure => Self::Structure,
            Analysis::Instruments => Self::InstrumentActivity,
            Analysis::Loudness => Self::Loudness,
            Analysis::Pace => Self::Pace,
        }
    }
}

pub fn run(command: &AppleCommand, out: &Output) -> Result<(), CoreError> {
    match command {
        AppleCommand::Status { refresh } => {
            status(*refresh, out);
            Ok(())
        }
        AppleCommand::Analyze { file, only } => analyze(file, only, out),
        AppleCommand::Map(_) => unreachable!("needs the library; see `map`"),
    }
}

fn apple_music_understanding_ready() -> bool {
    let caps = apple::capabilities(apple::default_cache_file().as_deref());
    caps.get(apple::music::FEATURE).is_ready()
}

fn require_music_understanding() -> Result<(), CoreError> {
    let caps = apple::capabilities(apple::default_cache_file().as_deref());
    let capability = caps.get(apple::music::FEATURE);
    if capability.is_ready() {
        return Ok(());
    }
    let message = capability
        .message
        .unwrap_or_else(|| "Music Understanding needs macOS 27 on an Apple silicon Mac".to_owned());
    Err(HelperError::Command {
        code: "unavailable".into(),
        message,
    }
    .into())
}

fn progress_style(label: &str) -> ProgressStyle {
    ProgressStyle::with_template(&format!("{label} {{wide_bar}} {{pos}}/{{len}} {{eta}}"))
        .expect("valid template")
}

pub fn map(library: &mut Library, args: &MapArgs, out: &Output) -> Result<(), CoreError> {
    let apple_ready = apple_music_understanding_ready();
    // `None` leaves the pass to choose: tracks to map, then every mapped
    // track whose grids haven't been compared.
    let ids: Option<Vec<TrackId>> = if args.tracks.is_empty() {
        None
    } else {
        Some(
            args.tracks
                .iter()
                .map(|s| resolve_track(library, s).map(|t| t.id))
                .collect::<Result<_, _>>()?,
        )
    };
    let to_map = match &ids {
        Some(ids) => ids.len(),
        None if apple_ready => music_pass::pending_ids(library)?.len(),
        None => music_pass::pending_local_ids(library)?.len(),
    };
    let bar = if out.is_json() {
        ProgressBar::hidden()
    } else {
        ProgressBar::with_draw_target(Some(to_map as u64), ProgressDrawTarget::stderr())
    };
    bar.set_style(progress_style("Mapping"));
    let bar = Mutex::new(bar);
    let on_progress = |progress: MusicPassProgress| {
        if let Ok(bar) = bar.lock() {
            if progress.stage == MusicPassStage::Grids && progress.done == 0 {
                bar.set_style(progress_style("Checking beat grids"));
                bar.set_length(u64::from(progress.total));
            }
            bar.set_position(u64::from(progress.done));
        }
    };
    let beats = BeatDirs::app_default();
    let options = MusicPassOptions {
        sessions: args.sessions.max(1),
        cancel: None,
        beats: beats.clone(),
    };
    let report = if apple_ready {
        music_pass::map_tracks(library, ids.as_deref(), &options, &on_progress)?
    } else {
        let model_dir = beats
            .as_ref()
            .map(|d| d.models.clone())
            .or_else(|| {
                std::env::var_os("OVERTONE_ACTIVITY_MODELS_DIR")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
            .ok_or_else(|| HelperError::Command {
                code: "unavailable".into(),
                message:
                    "couldn't locate Overtone's cache directory; set OVERTONE_ACTIVITY_MODELS_DIR"
                        .into(),
            })?;
        music_pass::map_tracks_local(library, ids.as_deref(), &options, &model_dir, &on_progress)?
    };
    if let Ok(bar) = bar.lock() {
        bar.finish_and_clear();
    }
    out.emit(&report, || {
        println!(
            "Mapped {} of {} track(s) in {:.1} s",
            report.mapped,
            report.analyzed,
            report.elapsed_ms as f64 / 1000.0
        );
        if report.grids_checked > 0 {
            println!(
                "Checked {} beat grid(s), {} to check by ear",
                report.grids_checked, report.grids_flagged
            );
        }
        for failure in report.failed.iter().chain(&report.grid_failed) {
            println!("  track {}: {}", failure.track_id.0, failure.message);
        }
        if let Some(reason) = &report.stopped {
            println!(
                "Stopped early, {} left for next time: {reason}",
                report.skipped
            );
        }
    });
    // A track with nothing to map is still analyzed. A pass that stopped,
    // such as when the helper didn't start, tried and failed.
    out.finish_batch(
        (report.succeeded + report.grids_checked) as usize,
        report.failed.len() + report.grid_failed.len() + usize::from(report.stopped.is_some()),
    );
    Ok(())
}

fn status(refresh: bool, out: &Output) {
    let cache = apple::default_cache_file();
    if refresh && let Some(file) = &cache {
        let _ = std::fs::remove_file(file);
    }
    let caps = apple::capabilities(cache.as_deref());
    out.emit(&caps, || {
        let mut t = table(&["Feature", "State", "Note"]);
        for (name, capability) in &caps.features {
            let note = capability
                .message
                .clone()
                .or_else(|| capability.reason.clone())
                .unwrap_or_default();
            t.add_row(vec![
                name.clone(),
                format!("{:?}", capability.state).to_lowercase(),
                note,
            ]);
        }
        println!("{t}");
        if let Some(helper) = &caps.helper {
            println!("Helper: {helper}");
        }
        if let Some(os) = &caps.os {
            println!("macOS: {os}");
        }
    });
}

fn analyze(file: &std::path::Path, only: &[Analysis], out: &Output) -> Result<(), CoreError> {
    require_music_understanding()?;
    let options = AnalyzeOptions {
        analyses: (!only.is_empty()).then(|| only.iter().map(|&a| a.into()).collect()),
        curve_interval: Some(music_map::CURVE_INTERVAL_SEC),
    };
    let path = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let analysis = apple::MusicAnalyzer::start()?.analyze(&path, &options)?;
    let map = only
        .is_empty()
        .then(|| music_map::build(&analysis))
        .flatten();
    let report = Report { analysis, map };
    out.emit(&report, || {
        print_summary(&report.analysis, report.map.as_ref());
    });
    Ok(())
}

#[derive(Serialize)]
struct Report {
    analysis: MusicAnalysis,
    map: Option<MusicMap>,
}

fn kind_name(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::Intro => "intro",
        SectionKind::Verse => "verse",
        SectionKind::Buildup => "buildup",
        SectionKind::Drop => "drop",
        SectionKind::Breakdown => "breakdown",
        SectionKind::Outro => "outro",
    }
}

fn print_map(map: &MusicMap) {
    println!("Sections:");
    for section in &map.sections {
        let bars = map
            .bars
            .iter()
            .filter(|&&b| b >= section.start_sec - 0.01 && b < section.end_sec - 0.01)
            .count();
        println!(
            "  {:>5}  {:<9}  {bars:>2} bars  energy {:.2}",
            clock(f64::from(section.start_sec)),
            kind_name(section.kind),
            section.energy
        );
    }
    for (instrument, name) in [(Instrument::Vocal, "Vocal"), (Instrument::Drum, "Drum")] {
        let intro = map.free_intro_sec(instrument);
        let outro = map.free_outro_sec(instrument);
        println!(
            "{name}-free intro: {} bars ({}), outro: {} bars ({})",
            map.bars_before(intro),
            clock(f64::from(intro)),
            map.bars_from(map.duration_sec - outro),
            clock(f64::from(outro))
        );
    }
}

fn print_summary(analysis: &MusicAnalysis, map: Option<&MusicMap>) {
    if let Some(rhythm) = &analysis.rhythm {
        if let Some(bpm) = rhythm.bpm {
            println!(
                "Tempo: {bpm:.1} BPM (or {:.1} / {:.1})",
                bpm / 2.0,
                bpm * 2.0
            );
        }
        println!("Beats: {}, bars: {}", rhythm.beats.len(), rhythm.bars.len());
    }
    if let Some(keys) = &analysis.keys {
        let names: Vec<String> = keys
            .iter()
            .map(|k| {
                let key = MusicalKey::new(k.pitch_class, k.minor);
                format!(
                    "{} ({}) {}–{}",
                    key.name(),
                    key.camelot(),
                    clock(k.start),
                    clock(k.end)
                )
            })
            .collect();
        println!("Key: {}", names.join(", "));
    }
    if let Some(map) = map {
        print_map(map);
    } else if let Some(structure) = &analysis.structure {
        let starts: Vec<String> = structure.sections.iter().map(|s| clock(s.start)).collect();
        println!(
            "Sections: {} starting {}; phrases: {}",
            structure.sections.len(),
            starts.join(" "),
            structure.phrases.len()
        );
    }
    if map.is_none() && analysis.instruments.is_some() {
        if let Some(intro) = analysis.vocal_free_intro() {
            println!("Vocal-free intro: {}", clock(intro));
        }
        if let Some(outro) = analysis.vocal_free_outro() {
            println!("Vocal-free outro: {}", clock(outro));
        }
    }
    if let Some(loudness) = &analysis.loudness
        && let Some(lufs) = loudness.integrated
    {
        println!("Loudness: {lufs:.1} LUFS");
    }
}

/// `m:ss`.
fn clock(seconds: f64) -> String {
    let total = std::time::Duration::from_secs_f64(seconds.max(0.0).round()).as_secs();
    format!("{}:{:02}", total / 60, total % 60)
}
