//! Read-only duplicate review over the indexed library.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use overtone_audio::analysis::duplicates::{self, AcousticMatch, Recording};
use overtone_ffmpeg::Ffmpeg;
use overtone_model::{Track, TrackId};
use rayon::prelude::*;
use serde::Serialize;
use ts_rs::TS;

use crate::scan::unix_millis;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DuplicateKind {
    MatchingPayload,
    SameRecording,
    PossibleExtendedEdit,
}

#[derive(Debug, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct DuplicatePair {
    pub first: TrackId,
    pub second: TrackId,
    pub kind: DuplicateKind,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DuplicateFailure {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Default, Serialize, TS)]
#[ts(export)]
pub struct DuplicateReport {
    pub pairs: Vec<DuplicatePair>,
    pub failed: Vec<DuplicateFailure>,
    /// Number of pairs sent through acoustic comparison after inexpensive checks.
    pub compared: usize,
    /// The search was stopped before every candidate group was compared.
    pub cancelled: bool,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[ts(export)]
pub struct DuplicateProgress {
    pub done: usize,
    pub total: usize,
}

/// A snapshot of indexed tracks is enough. No database connection is held
/// during audio decoding, and no files or database rows are changed.
///
/// Title groups are compared in parallel. Setting `cancel` stops the search
/// before the next pair is decoded and returns the matches found so far.
pub fn find(
    tracks: &[Track],
    exact_only: bool,
    cancel: Option<&AtomicBool>,
    on_progress: impl Fn(DuplicateProgress) + Sync,
) -> DuplicateReport {
    let mut hashes: BTreeMap<&str, Vec<&Track>> = BTreeMap::new();
    let mut titles = BTreeMap::new();
    for track in tracks.iter().filter(|t| t.missing_since.is_none()) {
        if let Some(hash) = &track.audio_hash {
            hashes.entry(hash).or_default().push(track);
        }
        if !exact_only && let Some(key) = candidate_key(track) {
            titles.entry(key).or_insert_with(Vec::new).push(track);
        }
    }
    let mut review = Review::default();
    for group in hashes.values().filter(|group| group.len() > 1) {
        for (i, &a) in group.iter().enumerate() {
            for &b in &group[i + 1..] {
                if matching_payload(a, b) && review.current(a) && review.current(b) {
                    review.add(a, b, DuplicateKind::MatchingPayload);
                }
            }
        }
    }
    let groups: Vec<_> = titles
        .into_values()
        .filter(|group| group.len() > 1)
        .collect();
    let total = groups.len();
    on_progress(DuplicateProgress { done: 0, total });
    let ffmpeg = (total > 0).then(|| Ffmpeg::locate().ok()).flatten();
    let stopped = || cancel.is_some_and(|flag| flag.load(Ordering::Acquire));
    let done = AtomicUsize::new(0);
    // Tracks belong to one title group each, so groups share only the
    // read-only file checks from the payload pass.
    let checked = &review.current;
    let parts: Vec<Review> = groups
        .par_iter()
        .map(|group| {
            let mut part = Review {
                checked: Some(checked),
                ..Review::default()
            };
            if !stopped() {
                part.compare_group(group, ffmpeg.as_ref(), &stopped);
            }
            let done = done.fetch_add(1, Ordering::AcqRel) + 1;
            on_progress(DuplicateProgress { done, total });
            part
        })
        .collect();
    let mut report = review.report;
    for part in parts {
        report.pairs.extend(part.report.pairs);
        report.failed.extend(part.report.failed);
        report.compared += part.report.compared;
    }
    report.cancelled = stopped();
    report
        .pairs
        .sort_unstable_by_key(|pair| (pair.kind, pair.first.0, pair.second.0));
    report.failed.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    report
}

#[derive(Default)]
struct Review<'a> {
    report: DuplicateReport,
    current: HashMap<TrackId, bool>,
    /// File checks already made, and reported if they failed.
    checked: Option<&'a HashMap<TrackId, bool>>,
}

impl Review<'_> {
    fn current(&mut self, track: &Track) -> bool {
        if let Some(&current) = self.checked.and_then(|checked| checked.get(&track.id)) {
            return current;
        }
        *self.current.entry(track.id).or_insert_with(|| {
            if let Err(reason) = check_file(track) {
                self.report.failed.push(DuplicateFailure {
                    path: track.path.clone(),
                    reason,
                });
                return false;
            }
            true
        })
    }

    fn fail(&mut self, track: &Track, reason: String) {
        self.report.failed.push(DuplicateFailure {
            path: track.path.clone(),
            reason,
        });
    }

    fn add(&mut self, a: &Track, b: &Track, kind: DuplicateKind) {
        let (first, second) = if a.id.0 < b.id.0 {
            (a.id, b.id)
        } else {
            (b.id, a.id)
        };
        self.report.pairs.push(DuplicatePair {
            first,
            second,
            kind,
        });
    }

    fn compare_group(
        &mut self,
        group: &[&Track],
        ffmpeg: Option<&Ffmpeg>,
        stopped: &impl Fn() -> bool,
    ) {
        let mut recordings = HashMap::new();
        for (i, &a) in group.iter().enumerate() {
            for &b in &group[i + 1..] {
                if matching_payload(a, b) || !possible_pair(a, b) {
                    continue;
                }
                if stopped() {
                    return;
                }
                for track in [a, b] {
                    recordings
                        .entry(track.id)
                        .or_insert_with(|| self.read(track, ffmpeg));
                }
                let Some((a_audio, b_audio)) =
                    recordings[&a.id].as_ref().zip(recordings[&b.id].as_ref())
                else {
                    continue;
                };
                self.report.compared += 1;
                if let Some(kind) = duplicates::compare(a_audio, b_audio) {
                    self.add(
                        a,
                        b,
                        match kind {
                            AcousticMatch::SameRecording => DuplicateKind::SameRecording,
                            AcousticMatch::PossibleExtendedEdit => {
                                DuplicateKind::PossibleExtendedEdit
                            }
                        },
                    );
                }
            }
            recordings.remove(&a.id);
        }
    }

    fn read(&mut self, track: &Track, ffmpeg: Option<&Ffmpeg>) -> Option<Recording> {
        if !self.current(track) {
            return None;
        }
        let result = duplicates::recording(Path::new(&track.path), ffmpeg)
            .map_err(|err| err.to_string())
            .and_then(|audio| check_file(track).map(|()| audio));
        match result {
            Ok(audio) => Some(audio),
            Err(reason) => {
                self.fail(track, reason);
                None
            }
        }
    }
}

fn check_file(track: &Track) -> Result<(), String> {
    let metadata = std::fs::metadata(&track.path).map_err(|err| err.to_string())?;
    let modified = metadata.modified().map_err(|err| err.to_string())?;
    if !metadata.is_file()
        || metadata.len() != track.file_size
        || unix_millis(modified) != track.modified_at
    {
        return Err("The file changed since it was indexed. Rescan the library.".into());
    }
    Ok(())
}

fn matching_payload(a: &Track, b: &Track) -> bool {
    a.audio_hash.is_some() && a.audio_hash == b.audio_hash
        // PCM payload bytes alone don't specify how to interpret the samples.
        && a.properties.format == b.properties.format
        && a.properties.sample_rate_hz == b.properties.sample_rate_hz
        && a.properties.channels == b.properties.channels
        && a.properties.bit_depth == b.properties.bit_depth
}

fn folded(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn candidate_key(track: &Track) -> Option<(String, String)> {
    let artist = folded(track.tags.artist.as_deref()?);
    let title = folded(track.tags.title.as_deref()?);
    let base = base_title(&title);
    (!artist.is_empty() && !base.is_empty()).then(|| (artist, base.to_owned()))
}

fn base_title(title: &str) -> &str {
    let qualifiers = [
        title.strip_suffix(')').and_then(|s| s.rsplit_once('(')),
        title.strip_suffix(']').and_then(|s| s.rsplit_once('[')),
        title.rsplit_once(" - "),
        title.rsplit_once(" – "),
        title.rsplit_once(" — "),
    ];
    for (base, suffix) in qualifiers.into_iter().flatten() {
        if matches!(
            suffix.trim(),
            "extended"
                | "extended mix"
                | "extended version"
                | "extended edit"
                | "radio edit"
                | "radio mix"
                | "radio version"
                | "short edit"
                | "short version"
                | "original mix"
                | "original version"
                | "album version"
                | "single version"
        ) {
            return base.trim_end();
        }
    }
    title
}

fn possible_pair(a: &Track, b: &Track) -> bool {
    let remixer = |track: &Track| {
        track
            .tags
            .remixer
            .as_deref()
            .map(folded)
            .filter(|s| !s.is_empty())
    };
    if let (Some(a), Some(b)) = (remixer(a), remixer(b))
        && a != b
    {
        return false;
    }
    // Keep the duration gate looser than the audio verifier. Some containers
    // report estimates and the audio comparison also measures edge silence.
    if let (Some(a), Some(b)) = (a.properties.duration_ms, b.properties.duration_ms)
        && a > 0
        && b > 0
    {
        return a.min(b) >= 15_000 && a.min(b) >= a.max(b) / 3;
    }
    true
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use overtone_library::ScannedTrack;
    use overtone_model::TrackTags;
    use overtone_testkit::{Fixture, Signal, TempLibrary, write_samples};

    use super::*;
    use crate::scan::import_paths;

    const SAMPLE_RATE: u32 = 24_000;

    // A changing chord progression with a deterministic beat and bassline.
    // Keep a common rhythm across alternate sections so it can't win on its own.
    fn music(seconds: u32, variant: u32) -> Vec<f32> {
        (0..SAMPLE_RATE * seconds)
            .map(|i| {
                let time = f64::from(i) / f64::from(SAMPLE_RATE);
                let chord = (i / (SAMPLE_RATE * 2) * 7 + variant * 3) % 12;
                let note = 110.0 * 2.0_f64.powf(f64::from(chord) / 12.0);
                let tone = |hz: f64| (std::f64::consts::TAU * hz * time).sin();
                let beat = 0.8 + 0.2 * tone(2.0);
                beat * (0.25 * tone(note)
                    + 0.14 * tone(note * 1.5)
                    + 0.10 * tone(note * 2.52)
                    + 0.10 * tone(note * 8.0))
            })
            .map(|sample| {
                #[allow(clippy::cast_possible_truncation, reason = "generated bounded samples")]
                let sample = sample as f32;
                sample
            })
            .collect()
    }

    fn write(temp: &TempLibrary, name: &str, samples: &[f32], fixture: Fixture) -> PathBuf {
        let path = temp
            .music_dir()
            .join(format!("{name}.{}", fixture.extension()));
        let spec = Signal {
            sample_rate: SAMPLE_RATE,
            channels: 1,
            ..Signal::cd(10_000.0)
        };
        write_samples(&path, samples, &spec, fixture).expect("write audio");
        path
    }

    fn matches(report: &DuplicateReport, a: &Track, b: &Track, kind: DuplicateKind) -> bool {
        report.pairs.iter().any(|pair| {
            pair.kind == kind
                && ((pair.first, pair.second) == (a.id, b.id)
                    || (pair.first, pair.second) == (b.id, a.id))
        })
    }

    #[test]
    fn separates_copies_and_extended_edits_from_a_shared_section() {
        let mut temp = TempLibrary::new();
        let original_audio = music(36, 1);
        let intro = music(11, 2);
        let outro = music(9, 3);
        let ext = [intro.as_slice(), &original_audio, &outro].concat();
        let middle = SAMPLE_RATE as usize * 18 + 1_300;
        let inserted = [&original_audio[..middle], &intro, &original_audio[middle..]].concat();
        let shared = SAMPLE_RATE as usize * 20;
        let remix = [&original_audio[..shared], &music(16, 4)].concat();
        let gain_adjusted = original_audio
            .iter()
            .map(|sample| *sample * 0.75)
            .collect::<Vec<_>>();
        let original = write(
            &temp,
            "original",
            &original_audio,
            Fixture::Wav { bits: 16 },
        );
        let copy = temp.music_dir().join("copy.wav");
        std::fs::copy(&original, &copy).expect("copy audio");
        let reencode = write(
            &temp,
            "reencode",
            &gain_adjusted,
            Fixture::Flac { bits: 24 },
        );
        let extended = write(&temp, "extended", &ext, Fixture::Flac { bits: 16 });
        let inserted = write(&temp, "inserted", &inserted, Fixture::Flac { bits: 16 });
        let remix = write(&temp, "remix", &remix, Fixture::Wav { bits: 16 });
        let named_remix = write(
            &temp,
            "named remix",
            &music(36, 3),
            Fixture::Wav { bits: 16 },
        );
        let mut paths = vec![
            original,
            copy,
            reencode,
            extended,
            inserted,
            remix,
            named_remix,
        ];
        for path in &mut paths {
            *path = path.canonicalize().expect("canonicalize");
        }
        import_paths(&mut temp.library, &paths).expect("index tracks");

        let tags = [
            "Song",
            "Wrong Title",
            "song",
            "Song [Extended Mix]",
            "Song - Extended Edit",
            "Song",
            "Song (Artist Remix)",
        ];
        let tracks = paths
            .iter()
            .zip(tags)
            .map(|(path, title)| {
                let path = path.to_str().expect("path string");
                let track = temp
                    .library
                    .track_by_path(path)
                    .expect("lookup")
                    .expect("indexed");
                temp.library
                    .upsert_scanned_batch_with(
                        &[ScannedTrack {
                            path: path.into(),
                            file_size: track.file_size,
                            modified_at: track.modified_at,
                            audio_hash: track.audio_hash,
                            properties: track.properties,
                            tags: TrackTags {
                                title: Some(title.into()),
                                artist: Some("DJ Name".into()),
                                ..TrackTags::default()
                            },
                            embedded: overtone_model::EmbeddedKeyBpm::default(),
                        }],
                        true,
                    )
                    .expect("set tags");
                temp.library.track(track.id).expect("updated")
            })
            .collect::<Vec<_>>();
        let [
            original,
            copy,
            reencode,
            extended,
            inserted,
            remix,
            named_remix,
        ] = tracks.as_slice()
        else {
            panic!("expected seven tracks");
        };
        let exact = find(&tracks, true, None, |_| {});
        assert_eq!(exact.compared, 0);
        assert_eq!(exact.pairs.len(), 1);
        assert!(matches(
            &exact,
            original,
            copy,
            DuplicateKind::MatchingPayload
        ));

        let report = find(&tracks, false, None, |_| {});
        assert!(report.failed.is_empty(), "{report:?}");
        assert_eq!(report.compared, 10);
        assert!(
            matches(&report, original, reencode, DuplicateKind::SameRecording),
            "{report:?}"
        );
        assert!(
            matches(
                &report,
                original,
                extended,
                DuplicateKind::PossibleExtendedEdit
            ),
            "{report:?}"
        );
        assert!(
            matches(
                &report,
                original,
                inserted,
                DuplicateKind::PossibleExtendedEdit
            ),
            "{report:?}"
        );
        assert!(
            report.pairs.iter().all(|pair| {
                [remix.id, named_remix.id]
                    .iter()
                    .all(|id| pair.first != *id && pair.second != *id)
            }),
            "{report:?}"
        );

        let stop = AtomicBool::new(true);
        let stopped = find(&tracks, false, Some(&stop), |_| {});
        assert!(stopped.cancelled);
        assert_eq!(stopped.compared, 0);
        assert_eq!(stopped.pairs.len(), 1, "payload matches come first");
        assert!(!report.cancelled);

        std::fs::write(&copy.path, "changed after scan").expect("change copy");
        let stale = find(&tracks, true, None, |_| {});
        assert!(stale.pairs.is_empty());
        assert_eq!(stale.failed.len(), 1);
        assert_eq!(stale.failed[0].path, copy.path);
    }
    #[test]
    fn finds_the_same_recording_after_lossy_encoding_and_resampling() {
        let Ok(ffmpeg) = Ffmpeg::locate() else {
            eprintln!("skipping: needs ffmpeg");
            return;
        };
        if !ffmpeg.has_encoder("libmp3lame").expect("query encoders") {
            eprintln!("skipping: needs ffmpeg with libmp3lame");
            return;
        }
        let temp = TempLibrary::new();
        let wav = write(&temp, "original", &music(30, 2), Fixture::Wav { bits: 16 });
        let mp3 = temp.music_dir().join("copy.mp3");
        let status = ffmpeg
            .command()
            .arg("-i")
            .arg(&wav)
            .args(["-c:a", "libmp3lame", "-b:a", "128k", "-ar", "44100"])
            .arg(&mp3)
            .status()
            .expect("run ffmpeg");
        assert!(status.success(), "couldn't encode the fixture");
        let a = duplicates::recording(&wav, Some(&ffmpeg)).expect("read WAV");
        let b = duplicates::recording(&mp3, Some(&ffmpeg)).expect("read MP3");
        assert_eq!(
            duplicates::compare(&a, &b),
            Some(AcousticMatch::SameRecording)
        );
    }

    // Music with energy above the waveform's Nyquist limit: a bright lead,
    // upper harmonics, and decaying noise bursts like hi-hats.
    fn bright(sample_rate: u32, seconds: u32) -> Vec<f32> {
        let mut noise = 0x2545_f491_u32;
        (0..sample_rate * seconds)
            .map(|i| {
                let time = f64::from(i) / f64::from(sample_rate);
                let tone = |hz: f64| (std::f64::consts::TAU * hz * time).sin();
                let chord = (i / (sample_rate * 2) * 7) % 12;
                let note = 110.0 * 2.0_f64.powf(f64::from(chord) / 12.0);
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let white = f64::from(noise) / f64::from(u32::MAX) * 2.0 - 1.0;
                let hat = (-(time * 8.0).fract() * 30.0).exp();
                let sample = 0.2 * tone(note)
                    + 0.1 * tone(note * 1.5)
                    + 0.08 * tone(note * 16.0)
                    + 0.08 * tone(note * 24.0)
                    + 0.15 * hat * white;
                #[allow(clippy::cast_possible_truncation, reason = "bounded samples")]
                let sample = sample as f32;
                sample
            })
            .collect()
    }

    #[test]
    fn finds_the_same_bright_recording_at_another_sample_rate() {
        let Ok(ffmpeg) = Ffmpeg::locate() else {
            eprintln!("skipping: needs ffmpeg");
            return;
        };
        if !ffmpeg.has_encoder("libmp3lame").expect("query encoders") {
            eprintln!("skipping: needs ffmpeg with libmp3lame");
            return;
        }
        let temp = TempLibrary::new();
        let wav = temp.music_dir().join("original.wav");
        let spec = Signal {
            sample_rate: 48_000,
            channels: 1,
            ..Signal::cd(10_000.0)
        };
        write_samples(&wav, &bright(48_000, 30), &spec, Fixture::Wav { bits: 16 })
            .expect("write audio");
        for (name, args) in [
            ("resampled.wav", &["-ar", "44100"][..]),
            (
                "copy.mp3",
                &["-c:a", "libmp3lame", "-b:a", "192k", "-ar", "44100"][..],
            ),
        ] {
            let out = temp.music_dir().join(name);
            let status = ffmpeg
                .command()
                .arg("-i")
                .arg(&wav)
                .args(args)
                .arg(&out)
                .status()
                .expect("run ffmpeg");
            assert!(status.success(), "couldn't encode {name}");
            let a = duplicates::recording(&wav, Some(&ffmpeg)).expect("read original");
            let b = duplicates::recording(&out, Some(&ffmpeg)).expect("read copy");
            assert_eq!(
                duplicates::compare(&a, &b),
                Some(AcousticMatch::SameRecording),
                "{name}"
            );
        }
    }
}
