use std::path::PathBuf;

use clap::Subcommand;
use overtone_core::CoreError;
use overtone_core::identify::{self, IdentifyProvider};
use overtone_core::library::Library;

use crate::output::Output;

#[derive(Debug, Subcommand)]
pub enum IdentifyCommand {
    /// Name the song playing at a moment of a recording. Sends an audio
    /// fingerprint of a few seconds around it, up to four times.
    Song {
        file: PathBuf,
        /// The moment: seconds, M:SS, or H:MM:SS.
        #[arg(value_parser = moment)]
        at: f64,
    },
    /// Allow lookups with Shazam. This isn't an official Shazam service for
    /// other apps, so it can stop working at any time.
    On,
    /// Stop allowing lookups.
    Off,
}

fn moment(text: &str) -> Result<f64, String> {
    let parts: Vec<&str> = text.split(':').collect();
    let mut total = 0.0;
    for (index, part) in parts.iter().enumerate() {
        let value: f64 = part
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite() && *v >= 0.0 && (index == 0 || *v < 60.0))
            .ok_or("use seconds, M:SS, or H:MM:SS")?;
        total = total * 60.0 + value;
    }
    if parts.len() > 3 {
        return Err("use seconds, M:SS, or H:MM:SS".into());
    }
    Ok(total)
}

pub fn run(library: &Library, command: &IdentifyCommand, out: &Output) -> Result<(), CoreError> {
    match command {
        IdentifyCommand::Song { file, at } => {
            let song = identify::identify_song(library, file, *at)?;
            out.emit(&song, || match &song {
                Some(song) => {
                    println!("{} - {}", song.artist, song.title);
                    if let Some(speed) = song.speed_percent {
                        println!("Playing at {speed:+.1}% speed");
                    }
                    if let Some(url) = &song.url {
                        println!("{url}");
                    }
                    println!("This isn't always right, so check it by ear. Remixes often come back as the original.");
                }
                None => println!("No match. Try another moment. Unreleased songs can't be identified."),
            });
            Ok(())
        }
        IdentifyCommand::On => set(library, Some(IdentifyProvider::Shazam), out),
        IdentifyCommand::Off => set(library, None, out),
    }
}

fn set(
    library: &Library,
    provider: Option<IdentifyProvider>,
    out: &Output,
) -> Result<(), CoreError> {
    identify::choose_provider(library, provider)?;
    out.emit(
        &serde_json::json!({ "provider": provider }),
        || match provider {
            Some(provider) => println!("Songs are identified with {}.", provider.label()),
            None => println!("Song identification is off."),
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::moment;

    #[test]
    fn reads_moments() {
        assert_eq!(moment("95.5"), Ok(95.5));
        assert_eq!(moment("10:05"), Ok(605.0));
        assert_eq!(moment("1:02:03"), Ok(3723.0));
        for bad in ["", "1:75", "-4", "1:2:3:4", "ten", "inf"] {
            assert!(moment(bad).is_err(), "{bad}");
        }
    }
}
