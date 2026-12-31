//! Export copies: new files in another format for USB sticks, older CDJs,
//! and phones. Originals are only read; an export never replaces a file.
//!
//! ffmpeg encodes, Symphonia checks the result (format, sample rate,
//! channels, and length), and only a verified file is moved into place.
//! Tags come from the source plus the track's current values in Overtone,
//! so a value the DJ set or accepted is in the copy. DJ software data
//! (Serato cues and beatgrids in GEOB frames) is not carried over.
//!
//! ffmpeg's M4A muxer has no place for some fields (BPM, key, label, and
//! others), so Overtone's own tag writer adds them to M4A copies.
//!
//! A player export ([`export_for_players`]) first checks each track against
//! the chosen players (see [`crate::players`]): a file they already read is
//! copied with its audio untouched (ffmpeg stream copy, new tags only), and
//! the rest are converted to AIFF.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use overtone_audio::analysis::Decoder;
use overtone_audio::tags::{FieldEdit, accepts_value, write_fields};
use overtone_ffmpeg::Ffmpeg;
use overtone_fs::{FsError, ProtectedRoots};
use overtone_library::Library;
use overtone_model::{AudioFormat, FieldSource, MetadataField, TrackId};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

use crate::CoreError;
use crate::audit::DEFAULT_AUDIT_THREADS;
use crate::players::{self, PlannedTrack, Player, PlayerAction, PlayerExportPlan};

pub mod usb;

/// What to export to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// AAC in `.m4a`, with Apple's encoder when available.
    Aac,
    /// MP3 (LAME), constant bitrate, ID3v2.3 tags.
    Mp3,
    Flac,
    /// AIFF with ID3v2 tags: the format every CDJ plays.
    Aiff,
    Wav,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Aac => "m4a",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
            Self::Aiff => "aiff",
            Self::Wav => "wav",
        }
    }

    pub fn is_lossless(self) -> bool {
        matches!(self, Self::Flac | Self::Aiff | Self::Wav)
    }

    fn muxer(self) -> &'static str {
        match self {
            Self::Aac => "ipod",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
            Self::Aiff => "aiff",
            Self::Wav => "wav",
        }
    }

    fn decoded_as(self) -> AudioFormat {
        match self {
            Self::Aac => AudioFormat::Aac,
            Self::Mp3 => AudioFormat::Mp3,
            Self::Flac => AudioFormat::Flac,
            Self::Aiff => AudioFormat::Aiff,
            Self::Wav => AudioFormat::Wav,
        }
    }
}

/// How to export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ExportSettings {
    pub format: ExportFormat,
    /// Lossy bitrate in kbps (AAC default 256, MP3 default 320).
    pub bitrate_kbps: Option<u32>,
    /// Resample to this rate; `None` keeps the source's.
    pub sample_rate_hz: Option<u32>,
    /// 16 or 24 for lossless formats; `None` keeps the source's (24 when
    /// the source is deeper).
    pub bit_depth: Option<u8>,
}

impl ExportSettings {
    /// AIFF, 16-bit, 44.1 kHz: plays on every Pioneer CDJ, including
    /// players without FLAC or hi-res support.
    pub fn cdj() -> Self {
        Self {
            format: ExportFormat::Aiff,
            bitrate_kbps: None,
            sample_rate_hz: Some(44_100),
            bit_depth: Some(16),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ExportOptions {
    pub threads: usize,
    pub cancel: Option<Arc<AtomicBool>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ExportedFile {
    pub track_id: TrackId,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ExportFailure {
    pub track_id: TrackId,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ExportReport {
    pub exported: Vec<ExportedFile>,
    pub failures: Vec<ExportFailure>,
    /// Tracks a player export left out, with the reason.
    #[serde(default)]
    pub skipped: Vec<ExportFailure>,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ExportProgress {
    pub done: u32,
    pub total: u32,
    pub track_id: TrackId,
}

/// How a job makes its copy.
#[derive(Debug, Clone, Serialize)]
enum Mode {
    Encode(ExportSettings),
    /// The audio stream copied unchanged into the same container, with
    /// new tags.
    Copy(AudioFormat),
}

struct Job {
    track: TrackId,
    source: PathBuf,
    dest: PathBuf,
    source_rate: Option<u32>,
    source_bits: Option<u8>,
    /// MP3, AAC, or unknown: decoders trim encoder padding, so lengths
    /// differ by more than a lossless round trip.
    source_lossy: bool,
    /// Opus or Vorbis in Ogg, where ffmpeg finds the tags on the audio stream
    /// rather than on the file.
    source_tags_on_stream: bool,
    duration_ms: Option<u64>,
    tags: Vec<(String, String)>,
    /// Values written into an M4A copy after ffmpeg, which drops them.
    m4a_tags: Vec<FieldEdit>,
    mode: Mode,
}

/// The ffmpeg muxer and file extension for a stream copy of `format`.
fn copy_container(format: AudioFormat) -> Option<(&'static str, &'static str)> {
    Some(match format {
        AudioFormat::Mp3 => ("mp3", "mp3"),
        AudioFormat::Aac | AudioFormat::Alac => ("ipod", "m4a"),
        AudioFormat::Flac => ("flac", "flac"),
        AudioFormat::Wav => ("wav", "wav"),
        AudioFormat::Aiff => ("aiff", "aiff"),
        AudioFormat::Opus => ("opus", "opus"),
        AudioFormat::Vorbis => ("ogg", "ogg"),
        AudioFormat::Other => return None,
    })
}

/// Whether `format` takes ID3 frames (and so BPM, key, and ISRC).
fn uses_id3(format: AudioFormat) -> bool {
    matches!(format, AudioFormat::Mp3 | AudioFormat::Aiff)
}

fn failed(path: &Path, message: impl Into<String>) -> FsError {
    FsError::io(path, std::io::Error::other(message.into()))
}

/// Every key ffmpeg may read `field` under from a source file: its own common
/// name, the ID3 frame, and the Vorbis names the scanner reads. ffmpeg ignores
/// case in keys.
fn source_keys(field: MetadataField) -> &'static [&'static str] {
    match field {
        MetadataField::Title => &["title"],
        MetadataField::Artist => &["artist"],
        MetadataField::Album => &["album"],
        MetadataField::AlbumArtist => &["album_artist", "albumartist", "album artist"],
        MetadataField::Remixer => &["TPE4", "remixer", "mixartist"],
        MetadataField::Label => &["publisher", "label", "organization"],
        MetadataField::Genre => &["genre"],
        MetadataField::Year => &["date", "year", "originaldate", "TYER", "TDOR", "TORY"],
        MetadataField::Bpm => &["TBPM", "bpm", "tempo", "tmpo"],
        MetadataField::Key => &["TKEY", "initialkey", "key"],
        MetadataField::Comment => &["comment"],
        MetadataField::Grouping => &["grouping", "TIT1", "GRP1"],
        MetadataField::CatalogNumber => &["catalognumber"],
        MetadataField::Isrc => &["TSRC", "isrc"],
        MetadataField::ReleaseDate => &["TDRL", "releasedate"],
        MetadataField::TrackNumber => &["track", "tracktotal", "totaltracks"],
        MetadataField::DiscNumber => &["disc", "disctotal", "totaldiscs"],
        // Only in Overtone, never in a file.
        MetadataField::StoreGenre => &[],
    }
}

/// The ffmpeg tag keys for the track's current values. ID3 formats also
/// get BPM and key frames.
fn tags_for(
    library: &Library,
    track: TrackId,
    container: AudioFormat,
) -> Result<Vec<(String, String)>, CoreError> {
    let mut tags = Vec::new();
    let id3 = uses_id3(container);
    for value in library.field_values(track)? {
        let Some(text) = value.value else {
            // Cleared in Overtone: an empty value stops ffmpeg from copying
            // the file's own.
            if value.source != FieldSource::File {
                tags.extend(
                    source_keys(value.field)
                        .iter()
                        .map(|key| ((*key).to_string(), String::new())),
                );
            }
            continue;
        };
        let key = match value.field {
            MetadataField::Title => "title",
            MetadataField::Artist => "artist",
            MetadataField::Album => "album",
            MetadataField::AlbumArtist => "album_artist",
            MetadataField::Genre => "genre",
            MetadataField::Comment => "comment",
            MetadataField::Grouping => "grouping",
            MetadataField::Label => "publisher",
            MetadataField::Year => "date",
            MetadataField::TrackNumber => "track",
            MetadataField::DiscNumber => "disc",
            MetadataField::Isrc if id3 => "TSRC",
            MetadataField::Bpm if id3 => "TBPM",
            MetadataField::Key if id3 => "TKEY",
            _ => continue,
        };
        tags.push((key.to_string(), text));
    }
    Ok(tags)
}

/// The track's values that ffmpeg leaves out of an M4A.
fn m4a_tags(
    library: &Library,
    track: TrackId,
    container: AudioFormat,
) -> Result<Vec<FieldEdit>, CoreError> {
    if !matches!(container, AudioFormat::Aac | AudioFormat::Alac) {
        return Ok(Vec::new());
    }
    Ok(library
        .field_values(track)?
        .into_iter()
        .filter(|value| {
            matches!(
                value.field,
                MetadataField::Remixer
                    | MetadataField::Label
                    | MetadataField::Bpm
                    | MetadataField::Key
                    | MetadataField::CatalogNumber
                    | MetadataField::Isrc
                    | MetadataField::ReleaseDate
            )
        })
        .filter_map(|value| {
            // A value a tag can't hold is left out, as for other formats.
            let text = value.value.filter(|v| accepts_value(value.field, v))?;
            Some(FieldEdit {
                field: value.field,
                value: Some(text),
            })
        })
        .collect())
}

/// A destination path in `dir` named after the source, with " (2)" and so
/// on when taken by an existing file or another export in this batch.
/// With `portable`, the name is cleaned for FAT drives and players.
///
/// `taken` holds this batch's names without case and in one Unicode form,
/// because most drives treat names that differ only in those as the same.
fn destination(
    dir: &Path,
    source: &Path,
    extension: &str,
    portable: bool,
    taken: &mut HashSet<String>,
) -> PathBuf {
    let mut stem = source
        .file_stem()
        .map_or_else(|| "track".into(), |s| s.to_string_lossy().into_owned());
    if portable {
        stem = players::portable_name(&stem);
    }
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} ({n}).{extension}")
        };
        let candidate = dir.join(&name);
        let folded: String = name.to_lowercase().nfc().collect();
        if !candidate.exists() && taken.insert(folded) {
            return candidate;
        }
        n += 1;
    }
}

fn ffmpeg_args(job: &Job, ffmpeg_caps: &Caps, temp: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-y".into(), "-i".into(), job.source.clone().into()];
    let container = match &job.mode {
        Mode::Encode(settings) => settings.format.decoded_as(),
        Mode::Copy(format) => *format,
    };
    let artwork = container != AudioFormat::Wav;
    args.extend(["-map", "0:a:0"].map(OsString::from));
    if artwork {
        args.extend(
            [
                "-map",
                "0:v?",
                "-c:v",
                "copy",
                "-disposition:v",
                "attached_pic",
            ]
            .map(OsString::from),
        );
    }
    // Naming a stream here stops ffmpeg from copying stream tags to stream
    // tags, which is what an Ogg copy of an Ogg file needs.
    let stream_to_file =
        job.source_tags_on_stream && !matches!(container, AudioFormat::Opus | AudioFormat::Vorbis);
    let tags_from = if stream_to_file { "0:s:a:0" } else { "0" };
    args.extend(["-map_metadata", tags_from].map(OsString::from));
    for (key, value) in &job.tags {
        args.push("-metadata".into());
        // Unix execve rejects NUL bytes in argv; strip any stray NULs from tags.
        let clean = value.replace('\0', "");
        args.push(format!("{key}={clean}").into());
    }
    let settings = match &job.mode {
        Mode::Encode(settings) => settings,
        Mode::Copy(format) => {
            args.extend(["-c:a", "copy"].map(OsString::from));
            match format {
                AudioFormat::Mp3 => args.extend(["-id3v2_version", "3"].map(OsString::from)),
                AudioFormat::Aiff => {
                    args.extend(["-write_id3v2", "1", "-id3v2_version", "3"].map(OsString::from));
                }
                _ => {}
            }
            let (muxer, _) = copy_container(*format).unwrap_or(("wav", "wav"));
            args.extend(["-f", muxer].map(OsString::from));
            args.push(temp.into());
            return args;
        }
    };

    let rate = settings.sample_rate_hz.or(job.source_rate);
    let resample = settings
        .sample_rate_hz
        .is_some_and(|r| Some(r) != job.source_rate);
    let bits = match settings.format {
        ExportFormat::Flac | ExportFormat::Aiff | ExportFormat::Wav => {
            Some(settings.bit_depth.unwrap_or_else(|| {
                if job.source_bits.unwrap_or(16) > 16 {
                    24
                } else {
                    16
                }
            }))
        }
        _ => None,
    };
    let reduce_depth = bits.is_some_and(|b| job.source_bits.is_some_and(|s| s > b));
    if resample || reduce_depth {
        let engine = if ffmpeg_caps.soxr {
            "resampler=soxr:precision=28"
        } else {
            "filter_size=64:phase_shift=10:cutoff=0.97:linear_interp=1"
        };
        let mut filter = format!("aresample={engine}");
        if reduce_depth {
            filter.push_str(":dither_method=triangular_hp");
        }
        if let Some(rate) = rate {
            filter.push_str(&format!(":osr={rate}"));
        }
        args.extend(["-af".into(), filter.into()]);
    }
    match settings.format {
        ExportFormat::Aac => {
            let codec = if ffmpeg_caps.aac_at { "aac_at" } else { "aac" };
            let kbps = settings.bitrate_kbps.unwrap_or(256);
            args.extend(["-c:a", codec, "-b:a"].map(OsString::from));
            args.push(format!("{kbps}k").into());
        }
        ExportFormat::Mp3 => {
            let kbps = settings.bitrate_kbps.unwrap_or(320);
            args.extend(["-c:a", "libmp3lame", "-b:a"].map(OsString::from));
            args.push(format!("{kbps}k").into());
            args.extend(["-id3v2_version", "3"].map(OsString::from));
        }
        ExportFormat::Flac => {
            args.extend(["-c:a", "flac", "-compression_level", "8"].map(OsString::from));
            if bits == Some(24) {
                args.extend(["-sample_fmt", "s32"].map(OsString::from));
            } else {
                args.extend(["-sample_fmt", "s16"].map(OsString::from));
            }
        }
        ExportFormat::Aiff => {
            let codec = if bits == Some(24) {
                "pcm_s24be"
            } else {
                "pcm_s16be"
            };
            args.extend(
                ["-c:a", codec, "-write_id3v2", "1", "-id3v2_version", "3"].map(OsString::from),
            );
        }
        ExportFormat::Wav => {
            let codec = if bits == Some(24) {
                "pcm_s24le"
            } else {
                "pcm_s16le"
            };
            args.extend(["-c:a", codec].map(OsString::from));
        }
    }
    args.extend(["-f", settings.format.muxer()].map(OsString::from));
    args.push(temp.into());
    args
}

struct Caps {
    aac_at: bool,
    soxr: bool,
}

/// Decodes the copy with Symphonia and checks it is what was asked for.
fn verify(job: &Job, temp: &Path) -> Result<(), String> {
    let mut decoder = Decoder::open(temp).map_err(|e| format!("the copy doesn't decode: {e}"))?;
    let info = decoder.info().clone();
    let (format, expected_rate, lossless) = match &job.mode {
        Mode::Encode(settings) => (
            settings.format.decoded_as(),
            settings.sample_rate_hz,
            settings.format.is_lossless(),
        ),
        Mode::Copy(format) => (*format, job.source_rate, format.is_lossless()),
    };
    if info.format != format {
        return Err(format!("the copy decodes as {:?}", info.format));
    }
    if let Some(rate) = expected_rate
        && info.sample_rate_hz != rate
    {
        return Err(format!(
            "the copy is {} Hz, not {rate} Hz",
            info.sample_rate_hz
        ));
    }
    while decoder
        .next_block()
        .map_err(|e| format!("the copy doesn't decode: {e}"))?
        .is_some()
    {}
    let ms = decoder.decoded_frames() * 1000 / u64::from(info.sample_rate_hz.max(1));
    if let Some(expected) = job.duration_ms {
        // Lossy encoders add or trim up to a few frames of delay, and
        // decoders trim it again when the source is lossy.
        let tolerance = if lossless && !job.source_lossy {
            50
        } else {
            500
        };
        if ms.abs_diff(expected) > tolerance {
            return Err(format!(
                "the copy is {ms} ms long, the source {expected} ms"
            ));
        }
    }
    Ok(())
}

/// Exports `ids` into `dir`. Never replaces an existing file.
pub fn export_tracks(
    library: &Library,
    ids: &[TrackId],
    dir: &Path,
    settings: &ExportSettings,
    options: &ExportOptions,
    roots: &ProtectedRoots,
    on_progress: &(dyn Fn(ExportProgress) + Sync),
) -> Result<ExportReport, CoreError> {
    roots.check(dir)?;
    let ffmpeg = Ffmpeg::locate()?;
    std::fs::create_dir_all(dir).map_err(|source| FsError::io(dir, source))?;
    let mut taken = HashSet::new();
    let mut jobs = Vec::with_capacity(ids.len());
    for &id in ids {
        jobs.push(job(
            library,
            id,
            dir,
            Mode::Encode(settings.clone()),
            false,
            &mut taken,
        )?);
    }
    run_jobs(&ffmpeg, &jobs, dir, options, roots, on_progress, Vec::new())
}

/// Checks `ids` against `players` and the drive, then exports: files the
/// players read are copied with their audio untouched, the rest converted,
/// and those that can't play left out. Refuses when the check found a
/// problem with the drive or folder. Never replaces an existing file.
pub fn export_for_players(
    library: &Library,
    ids: &[TrackId],
    dir: &Path,
    player_list: &[Player],
    options: &ExportOptions,
    roots: &ProtectedRoots,
    on_progress: &(dyn Fn(ExportProgress) + Sync),
) -> Result<ExportReport, CoreError> {
    let plan = players::plan_player_export(library, ids, dir, player_list)?;
    export_planned(library, &plan, dir, options, roots, on_progress)
}

fn export_planned(
    library: &Library,
    plan: &PlayerExportPlan,
    dir: &Path,
    options: &ExportOptions,
    roots: &ProtectedRoots,
    on_progress: &(dyn Fn(ExportProgress) + Sync),
) -> Result<ExportReport, CoreError> {
    if !plan.can_export() {
        return Err(CoreError::ExportRefused(plan.problems.join(" ")));
    }
    roots.check(dir)?;
    let ffmpeg = Ffmpeg::locate()?;
    std::fs::create_dir_all(dir).map_err(|source| FsError::io(dir, source))?;
    let mut taken = HashSet::new();
    let mut jobs = Vec::new();
    let mut skipped = Vec::new();
    for planned in &plan.tracks {
        let Some(mode) = player_mode(library, planned)? else {
            skipped.push(ExportFailure {
                track_id: planned.track_id,
                message: planned.reasons.join(" "),
            });
            continue;
        };
        jobs.push(job(library, planned.track_id, dir, mode, true, &mut taken)?);
    }
    run_jobs(&ffmpeg, &jobs, dir, options, roots, on_progress, skipped)
}

fn player_mode(library: &Library, planned: &PlannedTrack) -> Result<Option<Mode>, CoreError> {
    Ok(match &planned.action {
        PlayerAction::Skip => None,
        PlayerAction::Convert { settings } => Some(Mode::Encode(settings.clone())),
        PlayerAction::Copy => {
            let format = library.track(planned.track_id)?.properties.format;
            Some(match format.filter(|f| copy_container(*f).is_some()) {
                Some(format) => Mode::Copy(format),
                None => Mode::Encode(ExportSettings::cdj()),
            })
        }
    })
}

impl Mode {
    fn container_and_extension(&self) -> (AudioFormat, &'static str) {
        match self {
            Self::Encode(settings) => (settings.format.decoded_as(), settings.format.extension()),
            Self::Copy(format) => (*format, copy_container(*format).map_or("wav", |(_, e)| e)),
        }
    }
}

fn job(
    library: &Library,
    id: TrackId,
    dir: &Path,
    mode: Mode,
    portable: bool,
    taken: &mut HashSet<String>,
) -> Result<Job, CoreError> {
    let track = library.track(id)?;
    let source = PathBuf::from(&track.path);
    let (_, extension) = mode.container_and_extension();
    let dest = destination(dir, &source, extension, portable, taken);
    job_at(library, &track, dest, mode)
}

fn job_at(
    library: &Library,
    track: &overtone_model::Track,
    dest: PathBuf,
    mode: Mode,
) -> Result<Job, CoreError> {
    let id = track.id;
    let (container, _) = mode.container_and_extension();
    Ok(Job {
        track: id,
        dest,
        source: PathBuf::from(&track.path),
        source_rate: track.properties.sample_rate_hz,
        source_bits: track.properties.bit_depth,
        source_lossy: !matches!(
            track.properties.format,
            Some(AudioFormat::Flac | AudioFormat::Wav | AudioFormat::Aiff | AudioFormat::Alac)
        ),
        source_tags_on_stream: matches!(
            track.properties.format,
            Some(AudioFormat::Opus | AudioFormat::Vorbis)
        ),
        duration_ms: track.properties.duration_ms,
        tags: tags_for(library, id, container)?,
        m4a_tags: m4a_tags(library, id, container)?,
        mode,
    })
}

impl Caps {
    fn detect(ffmpeg: &Ffmpeg) -> Result<Self, CoreError> {
        Ok(Self {
            aac_at: ffmpeg.has_encoder("aac_at")?,
            soxr: ffmpeg.has_soxr()?,
        })
    }
}

static NEVER_CANCEL: AtomicBool = AtomicBool::new(false);

fn cancel_flag(options: &ExportOptions) -> &AtomicBool {
    options.cancel.as_deref().unwrap_or(&NEVER_CANCEL)
}

fn render(
    ffmpeg: &Ffmpeg,
    caps: &Caps,
    roots: &ProtectedRoots,
    job: &Job,
    temp: &Path,
    cancel: &AtomicBool,
) -> Result<(), FsError> {
    roots.check(temp)?;
    let args = ffmpeg_args(job, caps, temp);
    ffmpeg
        .job(&job.source, args)
        .run(cancel, |_| {})
        .map_err(|e| failed(&job.source, e.to_string()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(failed(&job.source, "cancelled"));
    }
    if !job.m4a_tags.is_empty() {
        write_fields(roots, temp, &job.m4a_tags).map_err(|e| failed(&job.source, e.to_string()))?;
    }
    verify(job, temp).map_err(|e| failed(&job.source, e))
}

fn run_jobs(
    ffmpeg: &Ffmpeg,
    jobs: &[Job],
    dir: &Path,
    options: &ExportOptions,
    roots: &ProtectedRoots,
    on_progress: &(dyn Fn(ExportProgress) + Sync),
    skipped: Vec<ExportFailure>,
) -> Result<ExportReport, CoreError> {
    let encodes_mp3 = jobs
        .iter()
        .any(|j| matches!(&j.mode, Mode::Encode(s) if s.format == ExportFormat::Mp3));
    if encodes_mp3 && !ffmpeg.has_encoder("libmp3lame")? {
        return Err(CoreError::Ffmpeg(overtone_ffmpeg::FfmpegError::Failed {
            input: dir.to_path_buf(),
            message: "this ffmpeg has no MP3 encoder (libmp3lame)".into(),
        }));
    }
    let caps = Caps::detect(ffmpeg)?;
    let total = u32::try_from(jobs.len()).unwrap_or(u32::MAX);
    let done = std::sync::atomic::AtomicU32::new(0);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(if options.threads == 0 {
            DEFAULT_AUDIT_THREADS
        } else {
            options.threads
        })
        .build()
        .map_err(|err| CoreError::Worker(err.to_string()))?;
    let cancel = cancel_flag(options);
    let results: Vec<Option<Result<ExportedFile, ExportFailure>>> = pool.install(|| {
        jobs.par_iter()
            .map(|job| {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let outcome = overtone_fs::create_new_via_temp(roots, &job.dest, |temp| {
                    render(ffmpeg, &caps, roots, job, temp, cancel)
                });
                if cancel.load(Ordering::Relaxed) && outcome.is_err() {
                    return None;
                }
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                on_progress(ExportProgress {
                    done: n,
                    total,
                    track_id: job.track,
                });
                Some(match outcome {
                    Ok(()) => Ok(ExportedFile {
                        track_id: job.track,
                        path: job.dest.display().to_string(),
                    }),
                    Err(err) => Err(ExportFailure {
                        track_id: job.track,
                        message: err.to_string(),
                    }),
                })
            })
            .collect()
    });
    let mut report = ExportReport {
        exported: Vec::new(),
        failures: Vec::new(),
        skipped,
        cancelled: false,
    };
    for result in results {
        match result {
            Some(Ok(file)) => report.exported.push(file),
            Some(Err(failure)) => report.failures.push(failure),
            None => report.cancelled = true,
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use overtone_library::ScannedTrack;
    use overtone_model::{AudioProperties, ErrorCode, TrackTags};
    use overtone_testkit::{Fixture, Signal, TempLibrary};

    use super::*;

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a fixture length in milliseconds"
    )]
    fn library_with_fixture(temp: &mut TempLibrary, bits: u16, rate: u32) -> TrackId {
        let signal = Signal {
            sample_rate: rate,
            ..Signal::cd(16_000.0)
        };
        let path = temp.add_fixture("Source Track", &signal, Fixture::Flac { bits });
        let (id, _) = temp
            .library
            .upsert_scanned(&ScannedTrack {
                path: path.display().to_string(),
                file_size: 1,
                modified_at: 1,
                audio_hash: None,
                properties: AudioProperties {
                    format: Some(AudioFormat::Flac),
                    sample_rate_hz: Some(rate),
                    bit_depth: Some(u8::try_from(bits).expect("bits")),
                    channels: Some(2),
                    bitrate_kbps: None,
                    duration_ms: Some((f64::from(signal.seconds) * 1000.0) as u64),
                },
                tags: TrackTags {
                    title: Some("From the file".into()),
                    ..TrackTags::default()
                },
                embedded: overtone_model::EmbeddedKeyBpm::default(),
            })
            .expect("insert");
        id
    }

    /// A 2 x 2 red PNG.
    const COVER_PNG: &[u8] =
        b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x02\
        \x00\x00\x00\x02\x08\x02\x00\x00\x00\xfd\xd4\x9a\x73\x00\x00\x00\x10\x49\x44\x41\
        \x54\x78\xda\x63\xf8\xcf\xc0\x00\x44\x0c\x10\x0a\x00\x1f\xee\x03\xfd\x63\x5e\xbb\
        \x5b\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

    /// ffmpeg has to decode a cover to learn its size before it can copy it,
    /// so an ffmpeg built without image decoders fails on every MP3 with art.
    #[test]
    fn exports_keep_the_cover_of_a_tagged_mp3() {
        export_keeps_cover("image/png", COVER_PNG);
        export_keeps_cover("image/tiff", include_bytes!("../tests/fixtures/cover.tiff"));
    }

    fn export_keeps_cover(mime: &str, cover: &[u8]) {
        let Ok(ffmpeg) = Ffmpeg::locate() else {
            eprintln!("skipping: needs ffmpeg");
            return;
        };
        if !ffmpeg.has_encoder("libmp3lame").expect("encoders") {
            eprintln!("skipping: this ffmpeg has no libmp3lame");
            return;
        }
        let temp = TempLibrary::new();
        let signal = Signal::cd(16_000.0);
        let wav = temp.add_fixture("Plain", &signal, Fixture::Wav { bits: 16 });
        let bare = temp.dir.path().join("bare.mp3");
        let status = std::process::Command::new(ffmpeg.path())
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(&wav)
            .args(["-c:a", "libmp3lame", "-b:a", "320k", "-id3v2_version", "0"])
            .arg(&bare)
            .status()
            .expect("run ffmpeg");
        assert!(status.success());

        // An ID3v2.3 tag with one APIC frame: Latin-1, front cover.
        let mut picture = format!("\0{mime}\0\x03\0").into_bytes();
        picture.extend_from_slice(cover);
        let mut frame = b"APIC".to_vec();
        frame.extend_from_slice(&u32::try_from(picture.len()).expect("size").to_be_bytes());
        frame.extend_from_slice(&[0, 0]);
        frame.extend_from_slice(&picture);
        let size = frame.len();
        let mut tagged = b"ID3\x03\0\0".to_vec();
        tagged.extend(
            [21, 14, 7, 0].map(|shift| u8::try_from((size >> shift) & 0x7f).expect("7 bits")),
        );
        tagged.extend_from_slice(&frame);
        tagged.extend(std::fs::read(&bare).expect("read"));
        let source = wav.with_file_name("With Cover.mp3");
        std::fs::write(&source, tagged).expect("write");

        let (id, _) = temp
            .library
            .upsert_scanned(&ScannedTrack {
                path: source.display().to_string(),
                file_size: 1,
                modified_at: 1,
                audio_hash: None,
                properties: AudioProperties {
                    format: Some(AudioFormat::Mp3),
                    sample_rate_hz: Some(44_100),
                    bit_depth: None,
                    channels: Some(2),
                    bitrate_kbps: Some(320),
                    duration_ms: None,
                },
                tags: TrackTags::default(),
                embedded: overtone_model::EmbeddedKeyBpm::default(),
            })
            .expect("insert");
        let report = export_tracks(
            &temp.library,
            &[id],
            &temp.dir.path().join("usb"),
            &ExportSettings::cdj(),
            &ExportOptions::default(),
            &ProtectedRoots::none(),
            &|_| {},
        )
        .expect("export");
        assert!(report.failures.is_empty(), "{report:?}");
        let exported = std::fs::read(&report.exported[0].path).expect("read");
        assert!(
            exported.windows(cover.len()).any(|w| w == cover),
            "the {mime} cover was dropped"
        );
    }

    #[test]
    fn cdj_preset_downsamples_hi_res_to_16_bit_aiff_with_the_djs_title() {
        if Ffmpeg::locate().is_err() {
            eprintln!("skipping: needs ffmpeg");
            return;
        }
        let mut temp = TempLibrary::new();
        let id = library_with_fixture(&mut temp, 24, 96_000);
        temp.library
            .set_user_field(id, MetadataField::Title, Some("My Title"))
            .expect("set");
        let out = temp.dir.path().join("usb");
        let report = export_tracks(
            &temp.library,
            &[id],
            &out,
            &ExportSettings::cdj(),
            &ExportOptions::default(),
            &ProtectedRoots::none(),
            &|_| {},
        )
        .expect("export");
        assert!(report.failures.is_empty(), "{report:?}");
        let path = PathBuf::from(&report.exported[0].path);
        assert_eq!(path.file_name().expect("name"), "Source Track.aiff");
        let decoder = Decoder::open(&path).expect("open");
        assert_eq!(decoder.info().sample_rate_hz, 44_100);
        assert_eq!(decoder.info().bits_per_sample, Some(16));
        let tags = overtone_audio::tags::read_metadata(&path)
            .expect("tags")
            .tags;
        assert_eq!(tags.title.as_deref(), Some("My Title"));

        // A second export never replaces the first.
        let again = export_tracks(
            &temp.library,
            &[id],
            &out,
            &ExportSettings::cdj(),
            &ExportOptions::default(),
            &ProtectedRoots::none(),
            &|_| {},
        )
        .expect("export again");
        assert!(again.exported[0].path.ends_with("Source Track (2).aiff"));
    }

    #[test]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a fixture length in milliseconds"
    )]
    fn player_export_copies_what_plays_and_converts_the_rest() {
        if Ffmpeg::locate().is_err() {
            eprintln!("skipping: needs ffmpeg");
            return;
        }
        let mut temp = TempLibrary::new();
        let hi_res = library_with_fixture(&mut temp, 24, 96_000);
        let signal = Signal::cd(16_000.0);
        let wav_path = temp.add_fixture("Club: Mix?", &signal, Fixture::Wav { bits: 16 });
        let (wav, _) = temp
            .library
            .upsert_scanned(&ScannedTrack {
                path: wav_path.display().to_string(),
                file_size: std::fs::metadata(&wav_path).expect("size").len(),
                modified_at: 1,
                audio_hash: None,
                properties: AudioProperties {
                    format: Some(AudioFormat::Wav),
                    sample_rate_hz: Some(44_100),
                    bit_depth: Some(16),
                    channels: Some(2),
                    bitrate_kbps: None,
                    duration_ms: Some((f64::from(signal.seconds) * 1000.0) as u64),
                },
                tags: TrackTags::default(),
                embedded: overtone_model::EmbeddedKeyBpm::default(),
            })
            .expect("insert");
        temp.library
            .set_user_field(wav, MetadataField::Title, Some("Tagged in Overtone"))
            .expect("set");
        let out = temp.dir.path().join("usb");
        let report = export_for_players(
            &temp.library,
            &[hi_res, wav],
            &out,
            &[Player::Cdj2000Nxs],
            &ExportOptions::default(),
            &ProtectedRoots::none(),
            &|_| {},
        )
        .expect("export");
        assert!(report.failures.is_empty(), "{report:?}");
        assert!(report.skipped.is_empty());

        // The 2000NXS reads neither FLAC nor 96 kHz: 24-bit AIFF at 48 kHz.
        let converted = PathBuf::from(&report.exported[0].path);
        assert_eq!(converted.file_name().expect("name"), "Source Track.aiff");
        let info = Decoder::open(&converted).expect("open").info().clone();
        assert_eq!(info.format, AudioFormat::Aiff);
        assert_eq!(info.sample_rate_hz, 48_000);
        assert_eq!(info.bits_per_sample, Some(24));

        // The WAV plays as it is: same samples, new tags, a FAT-safe name.
        let copied = PathBuf::from(&report.exported[1].path);
        assert_eq!(copied.file_name().expect("name"), "Club_ Mix_.wav");
        assert_eq!(
            overtone_audio::hash::audio_hash(&copied).expect("hash"),
            overtone_audio::hash::audio_hash(&wav_path).expect("hash"),
        );
        let tags = overtone_audio::tags::read_metadata(&copied)
            .expect("tags")
            .tags;
        assert_eq!(tags.title.as_deref(), Some("Tagged in Overtone"));
    }

    #[test]
    fn player_export_refuses_when_the_check_finds_a_problem() {
        let temp = TempLibrary::new();
        let err = export_for_players(
            &temp.library,
            &[],
            &temp.dir.path().join("usb"),
            &[],
            &ExportOptions::default(),
            &ProtectedRoots::none(),
            &|_| {},
        )
        .expect_err("no players");
        assert_eq!(err.code(), ErrorCode::ExportRefused);
    }

    /// ffmpeg reads the tags of an Ogg file as the audio stream's, so an
    /// export that copies only the file's own tags loses them.
    #[test]
    fn exports_from_opus_and_vorbis_keep_tags_the_library_does_not_hold() {
        let Ok(ffmpeg) = Ffmpeg::locate() else {
            eprintln!("skipping: needs ffmpeg");
            return;
        };
        let temp = TempLibrary::new();
        for (name, format) in [
            ("opus.ogg", AudioFormat::Opus),
            ("vorbis.ogg", AudioFormat::Vorbis),
        ] {
            let source = temp.dir.path().join(name);
            let status = std::process::Command::new(ffmpeg.path())
                .args(["-nostdin", "-v", "error", "-i"])
                .arg(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../ffmpeg/tests/fixtures")
                        .join(name),
                )
                .args(["-c", "copy", "-metadata:s:a:0", "REMIXER=The Remixer"])
                .args(["-metadata:s:a:0", "title=Old Title"])
                .arg(&source)
                .status()
                .expect("run ffmpeg");
            assert!(status.success());
            let (id, _) = temp
                .library
                .upsert_scanned(&ScannedTrack {
                    path: source.display().to_string(),
                    file_size: 1,
                    modified_at: 1,
                    audio_hash: None,
                    properties: AudioProperties {
                        format: Some(format),
                        ..AudioProperties::default()
                    },
                    tags: TrackTags {
                        title: Some("Library Title".into()),
                        ..TrackTags::default()
                    },
                    embedded: overtone_model::EmbeddedKeyBpm::default(),
                })
                .expect("insert");
            for export in [ExportFormat::Flac, ExportFormat::Aiff] {
                let report = export_tracks(
                    &temp.library,
                    &[id],
                    &temp.dir.path().join("out"),
                    &ExportSettings {
                        format: export,
                        bitrate_kbps: None,
                        sample_rate_hz: None,
                        bit_depth: None,
                    },
                    &ExportOptions::default(),
                    &ProtectedRoots::none(),
                    &|_| {},
                )
                .expect("export");
                assert!(report.failures.is_empty(), "{report:?}");
                let bytes = std::fs::read(&report.exported[0].path).expect("read");
                let has = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
                assert!(has("The Remixer"), "{name} as {export:?}");
                assert!(has("Library Title"), "{name} as {export:?}");
                assert!(!has("Old Title"), "{name} as {export:?}");
            }
        }
    }

    #[test]
    fn lossy_exports_verify_and_land() {
        let Ok(ffmpeg) = Ffmpeg::locate() else {
            eprintln!("skipping: needs ffmpeg");
            return;
        };
        let mut temp = TempLibrary::new();
        let id = library_with_fixture(&mut temp, 16, 44_100);
        let out = temp.dir.path().join("phone");
        let mut formats = vec![ExportFormat::Aac, ExportFormat::Flac, ExportFormat::Wav];
        if ffmpeg.has_encoder("libmp3lame").expect("encoders") {
            formats.push(ExportFormat::Mp3);
        }
        for format in formats {
            let report = export_tracks(
                &temp.library,
                &[id],
                &out,
                &ExportSettings {
                    format,
                    bitrate_kbps: None,
                    sample_rate_hz: None,
                    bit_depth: None,
                },
                &ExportOptions::default(),
                &ProtectedRoots::none(),
                &|_| {},
            )
            .expect("export");
            assert!(report.failures.is_empty(), "{format:?}: {report:?}");
            assert!(report.exported[0].path.ends_with(format.extension()));
        }
        // Only the exports are in the folder: no temporary files.
        let names: Vec<_> = std::fs::read_dir(&out)
            .expect("list")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert!(
            names
                .iter()
                .all(|n| !n.to_string_lossy().starts_with(".overtone-"))
        );
    }

    #[test]
    fn m4a_exports_carry_the_fields_ffmpeg_drops() {
        if Ffmpeg::locate().is_err() {
            eprintln!("skipping: needs ffmpeg");
            return;
        }
        let mut temp = TempLibrary::new();
        let id = library_with_fixture(&mut temp, 16, 44_100);
        for (field, value) in [
            (MetadataField::Label, "The Label"),
            (MetadataField::Key, "8A"),
            (MetadataField::Bpm, "173.5"),
            (MetadataField::Isrc, "GBAAA0000001"),
        ] {
            temp.library
                .set_user_field(id, field, Some(value))
                .expect("set");
        }
        let settings = ExportSettings {
            format: ExportFormat::Aac,
            bitrate_kbps: None,
            sample_rate_hz: None,
            bit_depth: None,
        };
        let report = export_tracks(
            &temp.library,
            &[id],
            &temp.dir.path().join("out"),
            &settings,
            &ExportOptions::default(),
            &ProtectedRoots::none(),
            &|_| {},
        )
        .expect("export");
        assert!(report.failures.is_empty(), "{report:?}");
        let tags = overtone_audio::tags::read_metadata(Path::new(&report.exported[0].path))
            .expect("read")
            .tags;
        assert_eq!(tags.label.as_deref(), Some("The Label"));
        assert_eq!(tags.key.as_deref(), Some("8A"));
        assert_eq!(tags.bpm, Some(173.5));
        assert_eq!(tags.isrc.as_deref(), Some("GBAAA0000001"));
    }

    #[test]
    fn names_that_differ_only_in_case_or_accents_encoding_get_their_own() {
        let dir = Path::new("/nonexistent/usb");
        let mut taken = HashSet::new();
        let mut name = |stem: &str| {
            destination(
                dir,
                &Path::new("/music").join(format!("{stem}.wav")),
                "aiff",
                false,
                &mut taken,
            )
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned()
        };
        assert_eq!(name("Intro"), "Intro.aiff");
        assert_eq!(name("intro"), "intro (2).aiff");
        assert_eq!(name("Caf\u{e9}"), "Caf\u{e9}.aiff");
        assert_eq!(name("Cafe\u{301}"), "Cafe\u{301} (2).aiff");
    }

    #[test]
    fn fields_the_dj_cleared_are_not_copied_from_the_file() {
        let Ok(ffmpeg) = Ffmpeg::locate() else {
            eprintln!("skipping: needs ffmpeg");
            return;
        };
        let mut temp = TempLibrary::new();
        let id = library_with_fixture(&mut temp, 16, 44_100);
        let bare = PathBuf::from(temp.library.track(id).expect("track").path);
        let tagged = bare.with_file_name("tagged.flac");
        let status = std::process::Command::new(ffmpeg.path())
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(&bare)
            .args(["-c", "copy", "-metadata", "GENRE=Jungle"])
            .args([
                "-metadata",
                "ORGANIZATION=Old Label",
                "-metadata",
                "BPM=174",
            ])
            .args(["-metadata", "ALBUM=Kept"])
            .arg(&tagged)
            .status()
            .expect("run ffmpeg");
        assert!(status.success());
        std::fs::rename(&tagged, &bare).expect("rename");
        for field in [
            MetadataField::Genre,
            MetadataField::Label,
            MetadataField::Bpm,
        ] {
            temp.library.set_user_field(id, field, None).expect("clear");
        }
        for format in [ExportFormat::Flac, ExportFormat::Aiff] {
            let report = export_tracks(
                &temp.library,
                &[id],
                &temp.dir.path().join("usb"),
                &ExportSettings {
                    format,
                    ..ExportSettings::cdj()
                },
                &ExportOptions::default(),
                &ProtectedRoots::none(),
                &|_| {},
            )
            .expect("export");
            assert!(report.failures.is_empty(), "{report:?}");
            let bytes = std::fs::read(&report.exported[0].path).expect("read");
            let has = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
            assert!(has("Kept"), "{format:?}");
            for gone in ["Jungle", "Old Label", "174"] {
                assert!(!has(gone), "{format:?} still has {gone}");
            }
        }

        // A stream copy for a player goes through the same tags.
        let report = export_for_players(
            &temp.library,
            &[id],
            &temp.dir.path().join("stick"),
            &[Player::Cdj3000],
            &ExportOptions::default(),
            &ProtectedRoots::none(),
            &|_| {},
        )
        .expect("export");
        let path = PathBuf::from(&report.exported[0].path);
        assert_eq!(path.extension().expect("extension"), "flac");
        let tags = overtone_audio::tags::read_metadata(&path)
            .expect("tags")
            .tags;
        assert_eq!((tags.genre, tags.label, tags.bpm), (None, None, None));
        assert_eq!(tags.album.as_deref(), Some("Kept"));
    }

    #[test]
    fn export_propagates_cancel_flag_into_render_and_stops_batch() {
        let flag = Arc::new(AtomicBool::new(false));
        let options = ExportOptions {
            threads: 1,
            cancel: Some(Arc::clone(&flag)),
        };
        assert!(std::ptr::eq(cancel_flag(&options), Arc::as_ptr(&flag)));

        let Ok(ffmpeg) = Ffmpeg::locate() else {
            eprintln!("skipping ffmpeg portion: needs ffmpeg");
            return;
        };
        let mut temp = TempLibrary::new();
        let a = library_with_fixture(&mut temp, 16, 44_100);
        let b_path = temp.add_fixture(
            "Second Track",
            &Signal::cd(16_000.0),
            Fixture::Flac { bits: 16 },
        );
        let (b, _) = temp
            .library
            .upsert_scanned(&ScannedTrack {
                path: b_path.display().to_string(),
                file_size: std::fs::metadata(&b_path).expect("size").len(),
                modified_at: 1,
                audio_hash: None,
                properties: AudioProperties {
                    format: Some(AudioFormat::Flac),
                    sample_rate_hz: Some(44_100),
                    bit_depth: Some(16),
                    channels: Some(2),
                    bitrate_kbps: None,
                    duration_ms: None,
                },
                tags: TrackTags::default(),
                embedded: overtone_model::EmbeddedKeyBpm::default(),
            })
            .expect("insert");

        // Cancelling render directly stops ffmpeg immediately.
        let caps = Caps::detect(&ffmpeg).expect("caps");
        let mut taken = HashSet::new();
        let out = temp.dir.path().join("cancelled");
        std::fs::create_dir_all(&out).expect("mkdir");
        let render_job = job(
            &temp.library,
            a,
            &out,
            Mode::Encode(ExportSettings::cdj()),
            false,
            &mut taken,
        )
        .expect("job");
        let temp_file = out.join("partial.aiff");
        let pre_cancelled = AtomicBool::new(true);
        let err = render(
            &ffmpeg,
            &caps,
            &ProtectedRoots::none(),
            &render_job,
            &temp_file,
            &pre_cancelled,
        )
        .expect_err("cancelled render must fail");
        assert!(err.to_string().contains("cancelled"), "{err}");

        // Cancelling mid-batch stops before the next track and reports cancelled.
        let batch_out = temp.dir.path().join("batch");
        let batch_cancel = Arc::new(AtomicBool::new(false));
        let cancel_on_progress = Arc::clone(&batch_cancel);
        let report = export_tracks(
            &temp.library,
            &[a, b],
            &batch_out,
            &ExportSettings::cdj(),
            &ExportOptions {
                threads: 1,
                cancel: Some(batch_cancel),
            },
            &ProtectedRoots::none(),
            &move |_| {
                cancel_on_progress.store(true, Ordering::Relaxed);
            },
        )
        .expect("export");
        assert!(report.cancelled);
        assert_eq!(report.exported.len(), 1);
        assert!(report.failures.is_empty(), "{report:?}");
    }

    #[test]
    fn export_tracks_refuses_protected_destination() {
        let mut temp = TempLibrary::new();
        let id = library_with_fixture(&mut temp, 16, 44_100);
        let protected_dir = temp.dir.path().join("protected");
        let roots = ProtectedRoots::new([protected_dir.clone()]);
        let err = export_tracks(
            &temp.library,
            &[id],
            &protected_dir,
            &ExportSettings::cdj(),
            &ExportOptions::default(),
            &roots,
            &|_| {},
        )
        .expect_err("protected root");
        assert!(matches!(err, CoreError::Fs(FsError::Protected { .. })));
        assert!(!protected_dir.exists());
    }
}
