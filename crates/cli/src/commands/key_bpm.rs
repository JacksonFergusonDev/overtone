use std::path::PathBuf;

use clap::{Args, ValueEnum};
use overtone_core::CoreError;
use overtone_core::key_bpm::{self, KeyBpmImportStatus, KeyBpmSources};
use overtone_core::library::Library;

use crate::output::{Output, table};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum App {
    Serato,
    Traktor,
    Rekordbox,
}

#[derive(Debug, Args)]
pub struct KeyBpmArgs {
    /// Read Serato 4's library from this master.sqlite instead of
    /// ~/Library/Application Support/Serato/Library/master.sqlite.
    #[arg(long, value_name = "PATH")]
    serato_library: Option<PathBuf>,
    /// Read database V2 from this _Serato_ folder (repeatable), used when
    /// there is no Serato 4 library. Defaults to ~/Music/_Serato_ and each
    /// drive's own.
    #[arg(long, value_name = "PATH")]
    serato_dir: Vec<PathBuf>,
    /// Read this collection.nml instead of the newest one in
    /// ~/Documents/Native Instruments.
    #[arg(long, value_name = "PATH")]
    traktor: Option<PathBuf>,
    /// Read this master.db instead of ~/Library/Pioneer/rekordbox/master.db.
    /// It is copied first, never opened in place.
    #[arg(long, value_name = "PATH")]
    rekordbox: Option<PathBuf>,
    /// Don't read this app (repeatable).
    #[arg(long, value_enum, value_name = "APP")]
    skip: Vec<App>,
}

pub fn run(library: &mut Library, args: &KeyBpmArgs, out: &Output) -> Result<(), CoreError> {
    let mut sources = KeyBpmSources::default_locations()?;
    if let Some(path) = &args.serato_library {
        sources.serato_master = Some(path.clone());
    }
    if !args.serato_dir.is_empty() {
        sources.serato_dirs.clone_from(&args.serato_dir);
        if args.serato_library.is_none() {
            sources.serato_master = None;
        }
    }
    if let Some(path) = &args.traktor {
        sources.traktor_collection = Some(path.clone());
    }
    if let Some(path) = &args.rekordbox {
        sources.rekordbox_db = Some(path.clone());
    }
    for app in &args.skip {
        match app {
            App::Serato => {
                sources.serato_master = None;
                sources.serato_dirs.clear();
            }
            App::Traktor => sources.traktor_collection = None,
            App::Rekordbox => sources.rekordbox_db = None,
        }
    }
    let report = key_bpm::import_key_bpm(library, &sources)?;
    out.emit(&report, || {
        let mut t = table(&["App", "Result", "In app", "Matched", "Read from"]);
        for import in &report.imports {
            let result = match import.status {
                KeyBpmImportStatus::Imported => "imported".to_string(),
                KeyBpmImportStatus::NotFound => "not found".to_string(),
                KeyBpmImportStatus::Failed => format!(
                    "failed: {}",
                    import.message.as_deref().unwrap_or("unknown error")
                ),
            };
            t.add_row(vec![
                import.source.display_name().to_string(),
                result,
                import.tracks_read.to_string(),
                import.matched.to_string(),
                import.paths.join("\n"),
            ]);
        }
        println!("{t}");
        println!("DJ app libraries are only read, never changed.");
    });
    Ok(())
}
