//! On-demand AAC M4A transcode cache for serving compact audio to mobile
//! companions without re-encoding already-lossy files.

use std::path::{Path, PathBuf};
use std::process::Command;

use overtone_library::CompanionAudioQuality;
use overtone_model::AudioFormat;

use crate::CompanionError;

/// Returns the MIME content type for a given [`AudioFormat`].
pub const fn content_type_for_format(format: Option<AudioFormat>) -> &'static str {
    match format {
        Some(AudioFormat::Flac) => "audio/flac",
        Some(AudioFormat::Wav) => "audio/wav",
        Some(AudioFormat::Aiff) => "audio/aiff",
        Some(AudioFormat::Alac | AudioFormat::Aac) => "audio/mp4",
        Some(AudioFormat::Mp3) => "audio/mpeg",
        Some(AudioFormat::Other) | None => "application/octet-stream",
    }
}

/// Resolves the file path and MIME type to serve for a track at `quality`.
///
/// Lossy files (`Mp3`, `Aac`) and `Original` requests always return the
/// original file directly. Lossless tracks requested at `Aac256` or `Aac192`
/// are transcoded once into `transcode_cache_dir` using `overtone-ffmpeg`
/// (`aac_at` on macOS, `aac` elsewhere) and cached for subsequent requests.
pub fn resolve_audio_file(
    source_path: &Path,
    format: Option<AudioFormat>,
    audio_hash: Option<&str>,
    track_id: i64,
    quality: CompanionAudioQuality,
    transcode_cache_dir: &Path,
) -> Result<(PathBuf, &'static str), CompanionError> {
    let bitrate_kbps = match quality {
        CompanionAudioQuality::Original => {
            return Ok((source_path.to_path_buf(), content_type_for_format(format)));
        }
        CompanionAudioQuality::Aac256 => 256u32,
        CompanionAudioQuality::Aac192 => 192u32,
    };

    if !format.is_some_and(AudioFormat::is_lossless) {
        return Ok((source_path.to_path_buf(), content_type_for_format(format)));
    }

    let key = audio_hash.map_or_else(|| format!("track-{track_id}"), |h| h.replace(':', "_"));
    let cached_path = transcode_cache_dir.join(format!("{key}-{bitrate_kbps}k.m4a"));
    if cached_path.is_file() {
        return Ok((cached_path, "audio/mp4"));
    }

    std::fs::create_dir_all(transcode_cache_dir).map_err(|source| CompanionError::Io {
        path: transcode_cache_dir.to_path_buf(),
        source,
    })?;

    let ffmpeg = overtone_ffmpeg::Ffmpeg::locate()
        .map_err(|err| CompanionError::Transcode(err.to_string()))?;

    let tmp_path = transcode_cache_dir.join(format!(
        ".tmp-{key}-{bitrate_kbps}k-{}.m4a",
        uuid::Uuid::new_v4().simple()
    ));

    let codec = if cfg!(target_os = "macos") {
        "aac_at"
    } else {
        "aac"
    };

    let output = Command::new(ffmpeg.path())
        .args(["-y", "-v", "error", "-i"])
        .arg(source_path)
        .args([
            "-vn",
            "-c:a",
            codec,
            "-b:a",
            &format!("{bitrate_kbps}k"),
            "-movflags",
            "+faststart",
        ])
        .arg(&tmp_path)
        .output()
        .map_err(|source| CompanionError::Io {
            path: ffmpeg.path().to_path_buf(),
            source,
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

    if let Err(err) = std::fs::rename(&tmp_path, &cached_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CompanionError::Io {
            path: cached_path,
            source: err,
        });
    }

    Ok((cached_path, "audio/mp4"))
}
