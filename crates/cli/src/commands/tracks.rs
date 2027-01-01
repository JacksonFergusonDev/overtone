use std::collections::HashMap;

use clap::Args;
use overtone_core::CoreError;
use overtone_core::library::Library;
use overtone_core::model::{
    AudioFormat, ImportCheck, ImportIssue, KeyBpmSource, QualityVerdict, ReviewStatus, Track, Vibe,
    VibeId,
};
use overtone_core::sync::{self, SeratoTags};
use serde::Serialize;

use super::{find_vibe, parse_vibe, resolve_track};
use crate::output::{Output, or_blank, table};

#[derive(Debug, Args)]
pub struct LsArgs {
    /// Only tracks directly in this vibe (for example `Dubs/Deep`).
    #[arg(long)]
    vibe: Option<String>,
    /// Only tracks whose files have gone missing.
    #[arg(long, conflicts_with = "needs_review")]
    missing: bool,
    /// Only tracks flagged by quality analysis and not reviewed yet.
    #[arg(long)]
    needs_review: bool,
    /// Only tracks whose integrity check (`audit --integrity`) found errors.
    #[arg(long)]
    damaged: bool,
    /// Only files declaring more than 16 bits whose audio is zero-padded
    /// (either the whole file or whole passages).
    #[arg(long)]
    padded: bool,
    /// Only tracks whose import check found something DJ apps are likely
    /// to refuse (wrong extension, truncation, broken tags).
    #[arg(long)]
    import_problems: bool,
    /// Only tracks with this import check finding, such as `ape_tag` or
    /// `truncated`.
    #[arg(long, value_name = "ISSUE", value_parser = parse_issue)]
    import_issue: Option<ImportIssue>,
}

fn parse_issue(value: &str) -> Result<ImportIssue, String> {
    ImportIssue::parse(value).ok_or_else(|| {
        let names: Vec<&str> = ImportIssue::ALL.iter().map(|i| i.as_str()).collect();
        format!("unknown issue; use one of: {}", names.join(", "))
    })
}

#[derive(Debug, Args)]
pub struct ShowArgs {
    /// Track id or file path.
    track: String,
    /// Also list import findings hidden by default, such as an FFmpeg
    /// Info frame that may shift cues between DJ apps.
    #[arg(long)]
    all_findings: bool,
}

pub fn ls(library: &Library, args: &LsArgs, out: &Output) -> Result<(), CoreError> {
    let vibe_filter = args
        .vibe
        .as_deref()
        .map(|name| find_vibe(library, &parse_vibe(name)?))
        .transpose()?;

    let damaged: std::collections::HashSet<_> = if args.damaged {
        library
            .tracks_with_integrity_errors()?
            .into_iter()
            .collect()
    } else {
        std::collections::HashSet::new()
    };
    let import_filter: Option<std::collections::HashSet<_>> =
        if args.import_problems || args.import_issue.is_some() {
            Some(
                library
                    .import_checks_with_findings()?
                    .into_iter()
                    .filter(|c| !args.import_problems || c.has_problems())
                    .filter(|c| {
                        args.import_issue
                            .is_none_or(|issue| c.findings.iter().any(|f| f.issue == issue))
                    })
                    .map(|c| c.track_id)
                    .collect(),
            )
        } else {
            None
        };
    let tracks: Vec<Track> = library
        .tracks()?
        .into_iter()
        .filter(|t| !args.missing || t.missing_since.is_some())
        .filter(|t| args.missing || t.missing_since.is_none())
        .filter(|t| !args.needs_review || needs_review(t))
        .filter(|t| !args.damaged || damaged.contains(&t.id))
        .filter(|t| !args.padded || is_padded(t))
        .filter(|t| import_filter.as_ref().is_none_or(|ids| ids.contains(&t.id)))
        .filter(|t| vibe_filter.as_ref().is_none_or(|v| t.vibes.contains(&v.id)))
        .collect();

    let names = vibe_names(library)?;
    out.emit(&tracks, || {
        if tracks.is_empty() {
            println!("No tracks match.");
            return;
        }
        let mut t = table(&[
            "ID", "Artist", "Title", "BPM", "Key", "Format", "Quality", "Vibes",
        ]);
        for track in &tracks {
            t.add_row(vec![
                track.id.0.to_string(),
                or_blank(track.tags.artist.as_deref()),
                or_blank(track.tags.title.as_deref()).or_file_name(&track.path),
                or_blank(track.key_bpm.bpm.map(|bpm| format!("{bpm:.0}"))),
                or_blank(key_text(track)),
                or_blank(track.properties.format.map(AudioFormat::as_str)),
                quality_label(track),
                vibe_list(&track.vibes, &names),
            ]);
        }
        println!("{t}");
        println!("{} tracks", tracks.len());
    });
    Ok(())
}

/// The key as Camelot, or as written when it isn't a key Overtone reads.
fn key_text(track: &Track) -> Option<String> {
    let key = track.key_bpm.key.as_ref()?;
    Some(key.camelot.clone().unwrap_or_else(|| key.raw.clone()))
}

fn source_note(source: Option<KeyBpmSource>, disagrees: bool) -> String {
    let mut note = source.map_or_default(|s| format!(" (from {})", s.display_name()));
    if disagrees {
        note.push_str(", other sources differ");
    }
    note
}

fn bpm_detail(track: &Track) -> String {
    let k = &track.key_bpm;
    k.bpm.map_or_else(String::new, |bpm| {
        format!("{bpm}{}", source_note(k.bpm_source, k.bpm_disagrees))
    })
}

fn key_detail(track: &Track) -> String {
    let k = &track.key_bpm;
    let Some(key) = &k.key else {
        return String::new();
    };
    let text = match (&key.camelot, &key.name) {
        (Some(camelot), Some(name)) => format!("{camelot} ({name})"),
        _ => key.raw.clone(),
    };
    format!("{text}{}", source_note(k.key_source, k.key_disagrees))
}

#[derive(Serialize)]
struct ShowOutput<'a> {
    track: &'a Track,
    vibes: Vec<&'a Vibe>,
    duplicates: Vec<i64>,
    integrity: Option<overtone_core::model::IntegrityCheck>,
    import_check: Option<ImportCheck>,
    loudness: Option<overtone_core::model::LoudnessReport>,
    /// Cues, loops, and beatgrid Serato wrote into the file, when it has any.
    serato: Option<SeratoTags>,
}

/// Reads Serato's cue, loop, and beatgrid tags. A file that is missing,
/// unreadable, or not an MP3, FLAC, WAV, AIFF, or MP4 has none to show.
fn serato_tags(track: &Track) -> Option<SeratoTags> {
    if track.missing_since.is_some() {
        return None;
    }
    sync::read_serato_tags(std::path::Path::new(&track.path))
        .ok()
        .filter(SeratoTags::has_serato_data)
}

fn serato_summary(tags: &SeratoTags) -> String {
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    let mut parts = vec![
        plural(tags.cue_count(), "cue"),
        plural(tags.loop_count(), "loop"),
    ];
    match &tags.beatgrid {
        Some(grid) => {
            let tempo = grid
                .first_bpm()
                .map_or_else(String::new, |bpm| format!("{bpm:.2} BPM, "));
            parts.push(format!(
                "beatgrid {tempo}{}",
                plural(grid.marker_count(), "marker")
            ));
        }
        None => parts.push("no beatgrid".to_string()),
    }
    if tags.markers2.as_ref().and_then(|m| m.bpm_locked) == Some(true) {
        parts.push("beatgrid locked".to_string());
    }
    parts.join(", ")
}

pub fn show(library: &Library, args: &ShowArgs, out: &Output) -> Result<(), CoreError> {
    let track = resolve_track(library, &args.track)?;
    let all_vibes = library.vibes()?;
    let vibes: Vec<&Vibe> = all_vibes
        .iter()
        .filter(|v| track.vibes.contains(&v.id))
        .collect();
    let duplicates: Vec<i64> = library
        .duplicates_of(track.id)?
        .into_iter()
        .map(|id| id.0)
        .collect();
    let payload = ShowOutput {
        track: &track,
        vibes,
        duplicates,
        integrity: library.integrity_check(track.id)?,
        import_check: if args.all_findings {
            library.import_check(track.id)?
        } else {
            overtone_core::import_check::visible_check(library, track.id)?
        },
        loudness: library.loudness(track.id)?,
        serato: serato_tags(&track),
    };
    out.emit(&payload, || {
        let t = &track.tags;
        let p = &track.properties;
        println!("{}", track.path);
        if track.missing_since.is_some() {
            println!("  (file is missing)");
        }
        let rows: [(&str, String); 12] = [
            ("ID", track.id.0.to_string()),
            ("Title", or_blank(t.title.as_deref())),
            ("Artist", or_blank(t.artist.as_deref())),
            ("Album", or_blank(t.album.as_deref())),
            ("Genre", or_blank(t.genre.as_deref())),
            ("BPM", bpm_detail(&track)),
            ("Key", key_detail(&track)),
            ("Format", or_blank(p.format.map(AudioFormat::as_str))),
            (
                "Sample rate",
                or_blank(p.sample_rate_hz.map(|hz| format!("{hz} Hz"))),
            ),
            ("Bit depth", or_blank(p.bit_depth)),
            (
                "Bitrate",
                or_blank(p.bitrate_kbps.map(|k| format!("{k} kbps"))),
            ),
            ("Quality", quality_label(&track)),
        ];
        for (label, value) in rows {
            if !value.is_empty() {
                println!("  {label:<12} {value}");
            }
        }
        if let Some(reason) = track.quality.as_ref().and_then(|q| q.reason.as_deref()) {
            println!("  {:<12} {reason}", "Why");
        }
        if let Some(l) = &payload.loudness {
            let db = |v: Option<f64>, unit: &str| v.map_or_else(|| "silent".to_string(), |v| format!("{v:.1} {unit}"));
            println!(
                "  {:<12} {} integrated, range {}, true peak {}",
                "Loudness",
                db(l.integrated_lufs, "LUFS"),
                l.loudness_range_lu.map_or_else(String::new, |v| format!("{v:.1} LU")),
                db(l.true_peak_dbtp, "dBTP"),
            );
            if l.clipped_runs > 0 {
                println!("  {:<12} {} clipped run(s) at full scale", "Clipping", l.clipped_runs);
            }
            if l.leading_silence_ms >= 500 {
                println!(
                    "  {:<12} {:.1} s before the first sound",
                    "Silence",
                    l.leading_silence_ms as f64 / 1000.0
                );
            }
        }
        if let Some(serato) = &payload.serato {
            println!("  {:<12} {}", "Serato", serato_summary(serato));
            for issue in &serato.issues {
                println!("  {:<12} couldn't read {issue}", "Serato");
            }
        }
        if let Some(check) = &payload.integrity {
            if check.clean {
                println!("  {:<12} no decode errors (ffmpeg {})", "Integrity", check.ffmpeg_version);
            } else if check.edge_only {
                println!(
                    "  {:<12} {} error(s), all in junk at the very start or end; the music decodes cleanly",
                    "Integrity", check.error_count
                );
            } else {
                println!(
                    "  {:<12} {} decode error(s) found by ffmpeg {}",
                    "Integrity", check.error_count, check.ffmpeg_version
                );
                for error in &check.errors {
                    println!("  {:<12} {error}", "");
                }
            }
        }
        if let Some(check) = &payload.import_check {
            if check.findings.is_empty() {
                println!("  {:<12} nothing DJ apps are likely to refuse", "Import");
            }
            for finding in &check.findings {
                let repair = if finding.repairable {
                    " (repairable: `overtone-cli repair`)"
                } else {
                    ""
                };
                println!(
                    "  {:<12} {}: {}{repair}",
                    "Import",
                    finding.issue.label(),
                    finding.detail
                );
            }
        }
        if !payload.vibes.is_empty() {
            let names: Vec<String> = payload.vibes.iter().map(|v| v.path.to_string()).collect();
            println!("  {:<12} {}", "Vibes", names.join(", "));
        }
        if !payload.duplicates.is_empty() {
            let ids: Vec<String> = payload.duplicates.iter().map(i64::to_string).collect();
            println!(
                "  {:<12} same audio as track {}",
                "Duplicates",
                ids.join(", ")
            );
        }
    });
    Ok(())
}

fn needs_review(track: &Track) -> bool {
    track
        .quality
        .as_ref()
        .is_some_and(|q| q.verdict.needs_review() && q.review == ReviewStatus::Unreviewed)
}

fn is_padded(track: &Track) -> bool {
    track.quality.as_ref().is_some_and(|q| q.bit_depth_padded)
}

fn quality_label(track: &Track) -> String {
    let Some(q) = &track.quality else {
        return String::new();
    };
    let verdict = match q.verdict {
        QualityVerdict::Unchecked => "unchecked",
        QualityVerdict::Pass => "pass",
        QualityVerdict::Warning => "warning",
        QualityVerdict::Suspect => "suspect",
        QualityVerdict::Inconclusive => "inconclusive",
    };
    match q.review {
        ReviewStatus::Unreviewed => verdict.to_string(),
        ReviewStatus::VerifiedOk => format!("{verdict} (verified OK)"),
        ReviewStatus::ReplaceWanted => format!("{verdict} (replace)"),
    }
}

fn vibe_names(library: &Library) -> Result<HashMap<VibeId, String>, CoreError> {
    Ok(library
        .vibes()?
        .into_iter()
        .map(|v| (v.id, v.path.to_string()))
        .collect())
}

fn vibe_list(ids: &[VibeId], names: &HashMap<VibeId, String>) -> String {
    ids.iter()
        .filter_map(|id| names.get(id).cloned())
        .collect::<Vec<_>>()
        .join(", ")
}

trait OrFileName {
    fn or_file_name(self, path: &str) -> String;
}

impl OrFileName for String {
    /// Falls back to the file name when a track has no title tag.
    fn or_file_name(self, path: &str) -> String {
        if !self.is_empty() {
            return self;
        }
        std::path::Path::new(path)
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }
}
