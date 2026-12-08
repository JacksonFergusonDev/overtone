//! `apple`: what Apple's on-device frameworks can do on this Mac, and
//! Music Understanding analysis of one file.

use std::path::PathBuf;

use clap::{Subcommand, ValueEnum};
use overtone_core::CoreError;
use overtone_core::apple::{self, AnalyzeOptions, HelperError, MusicAnalysis};
use overtone_core::model::MusicalKey;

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
    /// tempo, key, sections, vocal activity, and loudness. Only reads the
    /// file; nothing is saved.
    Analyze {
        file: PathBuf,
        /// Run only these analyses (faster).
        #[arg(long, value_enum, value_delimiter = ',')]
        only: Vec<Analysis>,
    },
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
    }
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
    let caps = apple::capabilities(apple::default_cache_file().as_deref());
    let capability = caps.get(apple::music::FEATURE);
    if !capability.is_ready() {
        let message = capability.message.unwrap_or_else(|| {
            "Music Understanding needs macOS 27 on an Apple silicon Mac".to_owned()
        });
        return Err(HelperError::Command {
            code: "unavailable".into(),
            message,
        }
        .into());
    }
    let options = AnalyzeOptions {
        analyses: (!only.is_empty()).then(|| only.iter().map(|&a| a.into()).collect()),
        activity_interval: None,
    };
    let path = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let analysis = apple::MusicAnalyzer::start()?.analyze(&path, &options)?;
    out.emit(&analysis, || print_summary(&analysis));
    Ok(())
}

fn print_summary(analysis: &MusicAnalysis) {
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
    if let Some(structure) = &analysis.structure {
        let starts: Vec<String> = structure.sections.iter().map(|s| clock(s.start)).collect();
        println!(
            "Sections: {} starting {}; phrases: {}",
            structure.sections.len(),
            starts.join(" "),
            structure.phrases.len()
        );
    }
    if analysis.instruments.is_some() {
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
