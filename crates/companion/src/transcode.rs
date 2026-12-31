//! On-demand Opus and AAC transcode cache for serving compact audio to mobile
//! companions without re-encoding already-lossy files.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use overtone_library::CompanionAudioQuality;
use overtone_model::{AudioFormat, TrackId, UnixMillis};

use crate::CompanionError;
use crate::token::now_millis;

/// Returns the MIME content type for a given [`AudioFormat`].
pub const fn content_type_for_format(format: Option<AudioFormat>) -> &'static str {
    match format {
        Some(AudioFormat::Flac) => "audio/flac",
        Some(AudioFormat::Wav) => "audio/wav",
        Some(AudioFormat::Aiff) => "audio/aiff",
        Some(AudioFormat::Alac | AudioFormat::Aac) => "audio/mp4",
        Some(AudioFormat::Mp3) => "audio/mpeg",
        Some(AudioFormat::Opus | AudioFormat::Vorbis) => "audio/ogg",
        Some(AudioFormat::Other) | None => "application/octet-stream",
    }
}

/// Default size the transcode cache is trimmed to (4 GiB, about 37 hours at
/// 256 kbps or 59 hours at 160 kbps).
pub const DEFAULT_CACHE_LIMIT_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// The desktop track to serve.
#[derive(Debug, Clone, Copy)]
pub struct AudioSource<'a> {
    pub path: &'a Path,
    pub format: Option<AudioFormat>,
    pub sample_rate_hz: Option<u32>,
    pub audio_hash: Option<&'a str>,
    pub track_id: TrackId,
    pub file_size: u64,
    pub modified_at: UnixMillis,
}

impl AudioSource<'_> {
    /// Names the audio in the cache, so a replaced file gets a new transcode.
    /// Without a hash, the file's size and modification time stand in.
    fn cache_key(&self) -> String {
        self.audio_hash.map_or_else(
            || {
                format!(
                    "track-{}-{}-{}",
                    self.track_id.0, self.file_size, self.modified_at
                )
            },
            |hash| hash.replace([':', '/'], "_"),
        )
    }

    /// This source as its file is now. The last scan's hash doesn't describe a
    /// file that changed since, so such a file goes without. Refuses a file
    /// changed so recently that it may be half written.
    pub fn on_disk(self) -> Result<Self, CompanionError> {
        let (file_size, modified_at) = self.file_state()?;
        if (file_size, modified_at) == (self.file_size, self.modified_at) {
            return Ok(self);
        }
        let age = now_millis().saturating_sub(modified_at);
        if (-WRONG_DATE_MS..SETTLE_MS).contains(&age) {
            return Err(CompanionError::SourceChanging(self.track_id));
        }
        Ok(Self {
            audio_hash: None,
            file_size,
            modified_at,
            ..self
        })
    }

    /// The file's size and modification time, as a scan stores them.
    fn file_state(&self) -> Result<(u64, UnixMillis), CompanionError> {
        let io = |source| CompanionError::Io {
            path: self.path.to_path_buf(),
            source,
        };
        let meta = std::fs::metadata(self.path).map_err(io)?;
        let modified_at = meta
            .modified()
            .map_err(io)?
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|since| i64::try_from(since.as_millis()).ok())
            .unwrap_or(0);
        Ok((meta.len(), modified_at))
    }
}

/// How long a changed file is left alone, as the home server's scans do.
const SETTLE_MS: i64 = 30_000;

/// A date further ahead than this is wrong, not recent.
const WRONG_DATE_MS: i64 = 60 * 60 * 1000;

/// Start of the name of a transcode that is still being written.
const TEMP_PREFIX: &str = ".tmp-";

/// An unfinished transcode untouched for this long was left by a process that
/// was killed, not one still being written (a day).
const ABANDONED_AFTER: Duration = Duration::from_hours(24);

/// Where transcodes are kept, and how much space they may use.
#[derive(Debug, Clone)]
pub struct TranscodeCache {
    pub dir: PathBuf,
    pub limit_bytes: u64,
}

impl TranscodeCache {
    /// Deletes the least recently served transcodes until the cache fits its
    /// limit. `keep` is never deleted, and neither is a transcode that is
    /// still being written. One that was abandoned half written is deleted.
    fn trim(&self, keep: &Path) -> std::io::Result<()> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&self.dir)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if !meta.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(TEMP_PREFIX) {
                if meta
                    .modified()?
                    .elapsed()
                    .is_ok_and(|age| age > ABANDONED_AFTER)
                {
                    std::fs::remove_file(entry.path())?;
                }
            } else if !name.starts_with('.') {
                files.push((meta.modified()?, meta.len(), entry.path()));
            }
        }
        let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
        files.sort();
        for (_, len, path) in files {
            if total <= self.limit_bytes {
                break;
            }
            if path != keep {
                std::fs::remove_file(&path)?;
                total = total.saturating_sub(len);
            }
        }
        Ok(())
    }
}

/// Apple's AAC encoder refuses sample rates above 48 kHz, so hi-res sources
/// are brought down to the rate in their own family (88.2 to 44.1, 96 to 48).
const fn aac_output_sample_rate(source_hz: Option<u32>) -> Option<u32> {
    match source_hz {
        Some(hz) if hz <= 48_000 => None,
        Some(hz) if hz % 44_100 == 0 => Some(44_100),
        _ => Some(48_000),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TranscodeCodec {
    Opus,
    Aac,
}

#[derive(Debug, Clone, Copy)]
struct TranscodeSpec {
    codec: TranscodeCodec,
    bitrate_kbps: u32,
    extension: &'static str,
    mime: &'static str,
}

const fn transcode_spec(quality: CompanionAudioQuality) -> Option<TranscodeSpec> {
    match quality {
        CompanionAudioQuality::Original => None,
        CompanionAudioQuality::Opus160 => Some(TranscodeSpec {
            codec: TranscodeCodec::Opus,
            bitrate_kbps: 160,
            extension: "opus",
            mime: "audio/ogg",
        }),
        CompanionAudioQuality::Opus128 => Some(TranscodeSpec {
            codec: TranscodeCodec::Opus,
            bitrate_kbps: 128,
            extension: "opus",
            mime: "audio/ogg",
        }),
        CompanionAudioQuality::Aac256 => Some(TranscodeSpec {
            codec: TranscodeCodec::Aac,
            bitrate_kbps: 256,
            extension: "m4a",
            mime: "audio/mp4",
        }),
        CompanionAudioQuality::Aac192 => Some(TranscodeSpec {
            codec: TranscodeCodec::Aac,
            bitrate_kbps: 192,
            extension: "m4a",
            mime: "audio/mp4",
        }),
    }
}

impl TranscodeCache {
    fn path_for(&self, source: &AudioSource<'_>, spec: TranscodeSpec) -> PathBuf {
        self.dir.join(format!(
            "{}-{}k.{}",
            source.cache_key(),
            spec.bitrate_kbps,
            spec.extension
        ))
    }
}

/// Whether serving `source` at `quality` would start an ffmpeg encode: the
/// source is lossless, a compact quality was asked for, and no transcode of
/// it is cached yet. Callers use it to limit how many encodes run at once.
#[must_use]
pub fn needs_transcode(
    source: &AudioSource<'_>,
    quality: CompanionAudioQuality,
    cache: &TranscodeCache,
) -> bool {
    transcode_spec(quality).is_some_and(|spec| {
        source.format.is_some_and(AudioFormat::is_lossless)
            && !cache.path_for(source, spec).exists()
    })
}

/// Resolves the file path and MIME type to serve for a track at `quality`.
///
/// Lossy files (`Mp3`, `Aac`, `Opus`, `Vorbis`) and `Original` requests always
/// return the original file directly. Lossless tracks requested at a compact
/// quality are transcoded once into `cache` using `overtone-ffmpeg` (`libopus`
/// for Opus, `aac_at` on macOS / `aac` elsewhere for AAC) and reused for
/// subsequent requests. `source` must describe the file as it is now (see
/// [`AudioSource::on_disk`]): a transcode of a file that changed meanwhile is
/// thrown away.
pub fn resolve_audio_file(
    source: &AudioSource<'_>,
    quality: CompanionAudioQuality,
    cache: &TranscodeCache,
) -> Result<(PathBuf, &'static str), CompanionError> {
    let original = || {
        (
            source.path.to_path_buf(),
            content_type_for_format(source.format),
        )
    };
    let Some(spec) = transcode_spec(quality) else {
        return Ok(original());
    };
    if !source.format.is_some_and(AudioFormat::is_lossless) {
        return Ok(original());
    }

    let key = source.cache_key();
    let cached_path = cache.path_for(source, spec);
    if cached_path.is_file() {
        // The modification time records the last use, for `trim`. Windows only
        // changes it through a handle opened for writing.
        if let Ok(file) = std::fs::File::options().write(true).open(&cached_path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        return Ok((cached_path, spec.mime));
    }

    std::fs::create_dir_all(&cache.dir).map_err(|err| CompanionError::Io {
        path: cache.dir.clone(),
        source: err,
    })?;

    let ffmpeg = overtone_ffmpeg::Ffmpeg::locate()
        .map_err(|err| CompanionError::Transcode(err.to_string()))?;

    let tmp_path = cache.dir.join(format!(
        "{TEMP_PREFIX}{key}-{}k-{}.{}",
        spec.bitrate_kbps,
        uuid::Uuid::new_v4().simple(),
        spec.extension
    ));

    let mut command = Command::new(ffmpeg.path());
    command
        .args(["-nostdin", "-y", "-v", "error", "-i"])
        .arg(source.path)
        .arg("-vn");
    match spec.codec {
        TranscodeCodec::Opus => {
            command.args([
                "-c:a",
                "libopus",
                "-b:a",
                &format!("{}k", spec.bitrate_kbps),
                "-vbr",
                "on",
                "-compression_level",
                "10",
                "-ar",
                "48000",
                "-f",
                "opus",
            ]);
        }
        TranscodeCodec::Aac => {
            let codec = if cfg!(target_os = "macos") {
                "aac_at"
            } else {
                "aac"
            };
            command.args(["-c:a", codec, "-b:a", &format!("{}k", spec.bitrate_kbps)]);
            if let Some(rate) = aac_output_sample_rate(source.sample_rate_hz) {
                command.args(["-ar", &rate.to_string()]);
            }
            command.args(["-movflags", "+faststart"]);
        }
    }
    let output = command
        .arg(&tmp_path)
        .output()
        .map_err(|err| CompanionError::Io {
            path: ffmpeg.path().to_path_buf(),
            source: err,
        })?;

    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(CompanionError::Transcode(format!(
            "ffmpeg exited with {}: {}",
            output.status,
            stderr.trim()
        )));
    }

    if !source
        .file_state()
        .is_ok_and(|now| now == (source.file_size, source.modified_at))
    {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CompanionError::SourceChanging(source.track_id));
    }

    if let Err(err) = std::fs::rename(&tmp_path, &cached_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CompanionError::Io {
            path: cached_path,
            source: err,
        });
    }
    // The transcode is ready either way; a failed trim is retried next time.
    let _ = cache.trim(&cached_path);

    Ok((cached_path, spec.mime))
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    #[test]
    fn hi_res_sources_are_resampled_within_their_family() {
        assert_eq!(aac_output_sample_rate(Some(44_100)), None);
        assert_eq!(aac_output_sample_rate(Some(48_000)), None);
        assert_eq!(aac_output_sample_rate(Some(88_200)), Some(44_100));
        assert_eq!(aac_output_sample_rate(Some(96_000)), Some(48_000));
        assert_eq!(aac_output_sample_rate(Some(176_400)), Some(44_100));
        assert_eq!(aac_output_sample_rate(None), Some(48_000));
    }

    #[test]
    fn a_replaced_file_without_a_hash_gets_a_new_cache_key() {
        let before = AudioSource {
            path: Path::new("/m/a.flac"),
            format: Some(AudioFormat::Flac),
            sample_rate_hz: Some(44_100),
            audio_hash: None,
            track_id: TrackId(7),
            file_size: 10,
            modified_at: 1,
        };
        let after = AudioSource {
            modified_at: 2,
            ..before
        };
        assert_ne!(before.cache_key(), after.cache_key());
    }

    fn flac_source(path: &Path) -> AudioSource<'_> {
        AudioSource {
            path,
            format: Some(AudioFormat::Flac),
            sample_rate_hz: Some(44_100),
            audio_hash: Some("blake3-payload-v1:abc"),
            track_id: TrackId(1),
            file_size: 10,
            modified_at: 1,
        }
    }

    #[test]
    fn only_a_first_compact_request_for_lossless_audio_needs_an_encode() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = TranscodeCache {
            dir: dir.path().to_path_buf(),
            limit_bytes: 1 << 20,
        };
        let path = Path::new("/m/a.flac");
        let source = flac_source(path);
        assert!(needs_transcode(
            &source,
            CompanionAudioQuality::Opus160,
            &cache
        ));
        assert!(needs_transcode(
            &source,
            CompanionAudioQuality::Opus128,
            &cache
        ));
        assert!(needs_transcode(
            &source,
            CompanionAudioQuality::Aac256,
            &cache
        ));
        assert!(needs_transcode(
            &source,
            CompanionAudioQuality::Aac192,
            &cache
        ));
        assert!(!needs_transcode(
            &source,
            CompanionAudioQuality::Original,
            &cache
        ));
        for lossy in [AudioFormat::Mp3, AudioFormat::Opus, AudioFormat::Vorbis] {
            let lossy_source = AudioSource {
                format: Some(lossy),
                ..source
            };
            assert!(!needs_transcode(
                &lossy_source,
                CompanionAudioQuality::Opus160,
                &cache
            ));
            assert!(!needs_transcode(
                &lossy_source,
                CompanionAudioQuality::Aac256,
                &cache
            ));
        }

        // Once the Opus 160 transcode exists, asking again needs no encode (but
        // Opus 128 and AAC 256 still do).
        let opus160_spec = transcode_spec(CompanionAudioQuality::Opus160).expect("spec");
        std::fs::write(cache.path_for(&source, opus160_spec), b"opus").expect("cached");
        assert!(!needs_transcode(
            &source,
            CompanionAudioQuality::Opus160,
            &cache
        ));
        assert!(needs_transcode(
            &source,
            CompanionAudioQuality::Opus128,
            &cache
        ));
        assert!(needs_transcode(
            &source,
            CompanionAudioQuality::Aac256,
            &cache
        ));

        // Once the AAC 256 transcode exists, asking again needs no encode (but
        // the 192 one still does).
        let aac256_spec = transcode_spec(CompanionAudioQuality::Aac256).expect("spec");
        std::fs::write(cache.path_for(&source, aac256_spec), b"m4a").expect("cached");
        assert!(!needs_transcode(
            &source,
            CompanionAudioQuality::Aac256,
            &cache
        ));
        assert!(needs_transcode(
            &source,
            CompanionAudioQuality::Aac192,
            &cache
        ));
    }

    #[test]
    fn trims_the_least_recently_served_transcodes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let now = SystemTime::now();
        for (name, age_s) in [("old.m4a", 30), ("mid.m4a", 20), ("new.m4a", 10)] {
            let path = dir.path().join(name);
            std::fs::write(&path, [0u8; 100]).expect("write");
            std::fs::File::options()
                .write(true)
                .open(&path)
                .expect("open")
                .set_modified(now - Duration::from_secs(age_s))
                .expect("age");
        }
        std::fs::write(dir.path().join(".tmp-x.m4a"), [0u8; 500]).expect("in flight");
        // Left by a server that was killed while it was encoding.
        let abandoned = dir.path().join(".tmp-killed.m4a");
        std::fs::write(&abandoned, [0u8; 500]).expect("abandoned");
        std::fs::File::options()
            .write(true)
            .open(&abandoned)
            .expect("open")
            .set_modified(now - Duration::from_hours(25))
            .expect("age");
        let cache = TranscodeCache {
            dir: dir.path().to_path_buf(),
            limit_bytes: 250,
        };
        cache.trim(&dir.path().join("old.m4a")).expect("trim");
        assert!(dir.path().join("old.m4a").exists(), "kept on request");
        assert!(!dir.path().join("mid.m4a").exists());
        assert!(dir.path().join("new.m4a").exists());
        assert!(dir.path().join(".tmp-x.m4a").exists());
        assert!(!abandoned.exists());
    }
}
