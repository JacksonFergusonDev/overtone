//! Read adjacent cue sheets as timestamped tracklists for local sets.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use overtone_model::SetChapter;

pub(super) fn chapters(sheet: &Path, recording: &Path) -> Vec<SetChapter> {
    if !sheet
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file())
    {
        return Vec::new();
    }
    let Some(name) = recording.file_name().and_then(|name| name.to_str()) else {
        return Vec::new();
    };
    let mut contents = String::new();
    if File::open(sheet)
        .and_then(|file| file.take(256 * 1024).read_to_string(&mut contents))
        .is_err()
    {
        return Vec::new();
    }
    parse(&contents, name)
}

fn cue_value(line: &str) -> &str {
    let text = line.trim();
    if let Some(quoted) = text.strip_prefix('"') {
        return quoted.split_once('"').map_or(quoted, |(value, _)| value);
    }
    text
}

fn parse(input: &str, name: &str) -> Vec<SetChapter> {
    let mut matched_file = false;
    let mut in_track = false;
    let mut title = "";
    let mut performer = "";
    let mut chapters = Vec::new();
    for line in input.trim_start_matches('\u{feff}').lines() {
        let Some((key, argument)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let value = cue_value(argument);
        match key.to_ascii_uppercase().as_str() {
            "FILE" => {
                let file_name = if argument.trim_start().starts_with('"') {
                    value
                } else {
                    value
                        .rsplit_once(char::is_whitespace)
                        .map_or(value, |(file, _)| file.trim_end())
                };
                matched_file = file_name == name;
                in_track = false;
            }
            "TRACK" => {
                in_track = matched_file
                    && argument
                        .split_whitespace()
                        .last()
                        .is_some_and(|kind| kind.eq_ignore_ascii_case("AUDIO"));
                title = "";
                performer = "";
            }
            "TITLE" if in_track => title = value,
            "PERFORMER" if in_track => performer = value,
            "INDEX" if in_track => {
                let mut parts = argument.split_whitespace();
                if parts.next() != Some("01") {
                    continue;
                }
                let Some(start_sec) = parts.next().and_then(timestamp) else {
                    continue;
                };
                let title = if performer.is_empty() || title.is_empty() {
                    title.to_owned()
                } else {
                    format!("{performer} – {title}")
                };
                chapters.push(SetChapter { start_sec, title });
                in_track = false;
            }
            _ => {}
        }
    }
    chapters.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    chapters.dedup_by(|a, b| a.start_sec.total_cmp(&b.start_sec).is_eq());
    chapters
}

fn timestamp(value: &str) -> Option<f64> {
    let mut pieces = value.split(':').map(str::parse::<u32>);
    let minutes = pieces.next()?.ok()?;
    let seconds = pieces.next()?.ok()?;
    let frames = pieces.next()?.ok()?;
    (pieces.next().is_none() && seconds < 60 && frames < 75)
        .then(|| f64::from(minutes) * 60.0 + f64::from(seconds) + f64::from(frames) / 75.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_the_recordings_indexes_and_ignores_pregaps() {
        let results = parse(
            "\u{feff}FILE \"Other.opus\" WAVE\nTRACK 01 AUDIO\nTITLE Other\nINDEX 01 00:00:00\nFILE \"Mix A.opus\" WAVE\nTRACK 02 AUDIO\nTITLE \"Unknown ID\"\nPERFORMER DJ\nINDEX 00 61:00:00\nINDEX 01 61:03:15",
            "Mix A.opus",
        );
        assert_eq!(
            results,
            vec![SetChapter {
                start_sec: 3663.2,
                title: "DJ – Unknown ID".to_owned()
            }]
        );
    }
}
