use clap::Subcommand;
use overtone_core::CoreError;
use overtone_core::library::Library;
use overtone_core::model::{EnergyLevel, TrackEnergy};

use super::resolve_tracks;
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub enum EnergyCommand {
    /// List the tracks that have an energy level.
    Ls,
    /// Give tracks (ids or paths) a level from 1 (calm) to 5 (peak).
    Set {
        #[arg(value_parser = parse_level)]
        level: EnergyLevel,
        #[arg(required = true)]
        tracks: Vec<String>,
    },
    /// Take the level off tracks (ids or paths).
    Clear {
        #[arg(required = true)]
        tracks: Vec<String>,
    },
}

fn parse_level(text: &str) -> Result<EnergyLevel, String> {
    text.parse::<u8>()
        .ok()
        .and_then(|level| EnergyLevel::try_from(level).ok())
        .ok_or_else(|| "use a whole number from 1 to 5".to_owned())
}

pub fn run(library: &Library, command: &EnergyCommand, out: &Output) -> Result<(), CoreError> {
    let (level, tracks) = match command {
        EnergyCommand::Ls => return list(library, out),
        EnergyCommand::Set { level, tracks } => (Some(*level), tracks),
        EnergyCommand::Clear { tracks } => (None, tracks),
    };
    let ids = resolve_tracks(library, tracks)?;
    library.set_track_energy(&ids, level)?;
    let changed: Vec<TrackEnergy> = library
        .track_energy()?
        .into_iter()
        .filter(|energy| ids.contains(&energy.track_id))
        .collect();
    out.emit(&changed, || match level {
        Some(level) => println!("Energy {} for {} tracks", u8::from(level), ids.len()),
        None => println!("Cleared the energy of {} tracks", ids.len()),
    });
    Ok(())
}

fn list(library: &Library, out: &Output) -> Result<(), CoreError> {
    let levels = library.track_energy()?;
    let tracks = library.tracks()?;
    out.emit(&levels, || {
        if levels.is_empty() {
            println!("No levels yet. Set one with `overtone-cli energy set <1-5> <tracks>`.");
            return;
        }
        let mut t = table(&["Energy", "Track"]);
        for energy in &levels {
            let track = tracks.iter().find(|track| track.id == energy.track_id);
            t.add_row(vec![
                u8::from(energy.level).to_string(),
                track.map_or_else(String::new, |track| track.path.clone()),
            ]);
        }
        println!("{t}");
    });
    Ok(())
}
