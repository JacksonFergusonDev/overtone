//! Measures the cue, loop, and beatgrid parser against real audio files.
//! Ignored by default; it only reads.
//!
//! ```sh
//! OVERTONE_SERATO_TAG_SAMPLES=/path/to/local/music \
//!     cargo test --release -p overtone-sync-serato --test real_tags -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use overtone_sync_serato::read_serato_tags;

fn audio_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            audio_files(&path, out);
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str())
            && matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp3" | "flac" | "wav" | "aif" | "aiff" | "m4a"
            )
        {
            out.push(path);
        }
    }
}

#[test]
#[ignore = "needs OVERTONE_SERATO_TAG_SAMPLES"]
fn real_files_parse_cleanly() {
    let root = PathBuf::from(
        std::env::var_os("OVERTONE_SERATO_TAG_SAMPLES")
            .expect("set OVERTONE_SERATO_TAG_SAMPLES to a folder of audio files"),
    );
    let mut files = Vec::new();
    audio_files(&root, &mut files);
    files.sort();
    assert!(!files.is_empty(), "no audio files under {}", root.display());

    // (clean, failed, none) per extension.
    let mut by_ext: BTreeMap<String, (u32, u32, u32)> = BTreeMap::new();
    let mut failures: Vec<String> = Vec::new();
    // Optionally dump one row per file for comparison with another parser.
    let mut dump = String::new();
    let (mut cues, mut loops, mut grids, mut multi_marker_grids, mut no_footer) = (0, 0, 0, 0, 0);
    for path in &files {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let row = by_ext.entry(ext).or_default();
        match read_serato_tags(path) {
            Err(error) => {
                row.1 += 1;
                failures.push(format!("{}: {error}", path.display()));
            }
            Ok(tags) if !tags.issues.is_empty() => {
                row.1 += 1;
                for issue in &tags.issues {
                    failures.push(format!("{}: {issue}", path.display()));
                }
            }
            Ok(tags) if !tags.has_serato_data() => row.2 += 1,
            Ok(tags) => {
                row.0 += 1;
                let m2 = tags.markers2.as_ref();
                dump.push_str(&format!(
                    "{}\t{}\t{}\t{}\n",
                    path.display(),
                    m2.map_or(0, |m| m.cues.len()),
                    m2.map_or(0, |m| m.loops.len()),
                    tags.beatgrid
                        .as_ref()
                        .map_or(0, overtone_sync_serato::tags::BeatGrid::marker_count),
                ));
                cues += tags.cue_count();
                loops += tags.loop_count();
                if let Some(grid) = &tags.beatgrid {
                    grids += 1;
                    multi_marker_grids += usize::from(grid.marker_count() > 1);
                    no_footer += usize::from(grid.footer.is_none());
                }
            }
        }
    }
    if let Some(out) = std::env::var_os("OVERTONE_SERATO_TAG_DUMP") {
        std::fs::write(out, dump).expect("write dump");
    }
    println!("{} files under {}", files.len(), root.display());
    for (ext, (clean, failed, none)) in &by_ext {
        println!("  {ext:<5} clean {clean:>4}  failed {failed:>4}  no Serato data {none:>4}");
    }
    let totals = by_ext
        .values()
        .fold((0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2));
    println!(
        "total clean {}  failed {}  no Serato data {}",
        totals.0, totals.1, totals.2
    );
    println!(
        "{cues} cues, {loops} loops, {grids} beatgrids ({multi_marker_grids} with several markers, {no_footer} without a footer byte)"
    );
    let mut reasons: BTreeMap<String, u32> = BTreeMap::new();
    for failure in &failures {
        let reason = failure
            .split_once(": ")
            .map_or(failure.as_str(), |(_, r)| r);
        *reasons.entry(reason.to_string()).or_default() += 1;
    }
    for (reason, count) in &reasons {
        println!("  {count:>4} x {reason}");
    }
    for failure in failures.iter().take(10) {
        println!("  e.g. {failure}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
}
