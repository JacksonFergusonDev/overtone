//! Where analysis gets its samples: Symphonia, or ffmpeg as a fallback for
//! files Symphonia can't decode (HE-AAC, Opus, WMA, damaged containers).

use std::path::{Path, PathBuf};

use overtone_ffmpeg::{DecodeOptions, Ffmpeg, PcmReader};
use overtone_model::AudioFormat;

use super::decode::{Block, Decoder, StreamInfo};
use crate::AudioError;

/// Frames per block read from ffmpeg.
const FFMPEG_BLOCK_FRAMES: usize = 4096;

pub(crate) enum Source {
    Symphonia(Decoder),
    Ffmpeg(FfmpegSource),
}

pub(crate) struct FfmpegSource {
    path: PathBuf,
    pcm: Option<PcmReader>,
    buf: Vec<f32>,
    info: StreamInfo,
    frames: u64,
    bitrate_kbps: Option<u32>,
}

impl Source {
    /// Opens `path` with Symphonia, falling back to `ffmpeg` when Symphonia
    /// reports an unsupported codec.
    pub(crate) fn open(path: &Path) -> Result<Self, AudioError> {
        Self::open_with_fallback(path, None)
    }

    /// Like [`Self::open`], optionally seeking to `start_sec` seconds into the
    /// stream when positive.
    pub(crate) fn open_with_fallback(
        path: &Path,
        start_sec: Option<f64>,
    ) -> Result<Self, AudioError> {
        let start_sec = start_sec.filter(|&sec| sec.is_finite() && sec > 0.0);
        match Decoder::open(path) {
            Ok(mut decoder) => {
                if let Some(sec) = start_sec {
                    let rate = f64::from(decoder.info().sample_rate_hz.max(1));
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let start_frame = (sec * rate).round() as u64;
                    decoder.seek_to_frame(start_frame)?;
                }
                Ok(Self::Symphonia(decoder))
            }
            Err(AudioError::UnsupportedCodec { .. }) => {
                let ffmpeg = Ffmpeg::locate().map_err(|err| AudioError::Decode {
                    path: path.to_path_buf(),
                    message: err.to_string(),
                })?;
                let start = start_sec.map(std::time::Duration::from_secs_f64);
                Self::ffmpeg_from(&ffmpeg, path, start)
            }
            Err(err) => Err(err),
        }
    }

    pub(crate) fn ffmpeg(ffmpeg: &Ffmpeg, path: &Path) -> Result<Self, AudioError> {
        Self::ffmpeg_from(ffmpeg, path, None)
    }

    /// Like [`Self::ffmpeg`], with the first block starting `start` into the stream.
    pub(crate) fn ffmpeg_from(
        ffmpeg: &Ffmpeg,
        path: &Path,
        start: Option<std::time::Duration>,
    ) -> Result<Self, AudioError> {
        let options = DecodeOptions {
            start,
            ..DecodeOptions::default()
        };
        let pcm = ffmpeg
            .decode(path, &options)
            .map_err(|err| AudioError::Decode {
                path: path.to_path_buf(),
                message: err.to_string(),
            })?;
        let properties = crate::tags::read_metadata(path).ok().map(|m| m.properties);
        let format = properties
            .as_ref()
            .and_then(|p| p.format)
            .or_else(|| {
                path.extension()
                    .and_then(|e| e.to_str())
                    .and_then(AudioFormat::from_extension)
            })
            .unwrap_or(AudioFormat::Other);
        let info = StreamInfo {
            format,
            container: "ffmpeg",
            sample_rate_hz: pcm.sample_rate(),
            channels: pcm.channels(),
            bits_per_sample: properties.as_ref().and_then(|p| p.bit_depth.map(u32::from)),
            frames_hint: None,
        };
        let channels = usize::from(pcm.channels());
        Ok(Self::Ffmpeg(FfmpegSource {
            path: path.to_path_buf(),
            pcm: Some(pcm),
            buf: vec![0.0; FFMPEG_BLOCK_FRAMES * channels],
            info,
            frames: 0,
            bitrate_kbps: properties.and_then(|p| p.bitrate_kbps),
        }))
    }

    pub(crate) fn info(&self) -> &StreamInfo {
        match self {
            Self::Symphonia(d) => d.info(),
            Self::Ffmpeg(f) => &f.info,
        }
    }

    pub(crate) fn next_block(&mut self) -> Result<Option<Block<'_>>, AudioError> {
        match self {
            Self::Symphonia(d) => d.next_block(),
            Self::Ffmpeg(f) => f.next_block(),
        }
    }

    pub(crate) fn decoded_frames(&self) -> u64 {
        match self {
            Self::Symphonia(d) => d.decoded_frames(),
            Self::Ffmpeg(f) => f.frames,
        }
    }

    pub(crate) fn skipped_packets(&self) -> u64 {
        match self {
            Self::Symphonia(d) => d.skipped_packets(),
            Self::Ffmpeg(_) => 0,
        }
    }

    /// Average bitrate over `duration_secs`: measured from packet sizes
    /// with Symphonia, or the container's figure with ffmpeg.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "bitrates are small positive values"
    )]
    pub(crate) fn bitrate_kbps(&self, duration_secs: f64) -> Option<u32> {
        match self {
            Self::Symphonia(d) => (duration_secs > 0.0)
                .then(|| (d.packet_bytes() as f64 * 8.0 / duration_secs / 1000.0).round() as u32),
            Self::Ffmpeg(f) => f.bitrate_kbps,
        }
    }

    pub(crate) fn decoded_by_ffmpeg(&self) -> bool {
        matches!(self, Self::Ffmpeg(_))
    }
}

impl FfmpegSource {
    fn next_block(&mut self) -> Result<Option<Block<'_>>, AudioError> {
        let Some(pcm) = self.pcm.as_mut() else {
            return Ok(None);
        };
        let channels = usize::from(self.info.channels);
        let mut filled = 0;
        // Fill whole frames; the reader can return partial frames.
        while filled < self.buf.len() {
            let n = pcm
                .read(&mut self.buf[filled..])
                .map_err(|err| AudioError::Decode {
                    path: self.path.clone(),
                    message: err.to_string(),
                })?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        let whole = filled - filled % channels;
        if whole == 0 {
            let pcm = self.pcm.take().expect("checked above");
            pcm.finish().map_err(|err| AudioError::Decode {
                path: self.path.clone(),
                message: err.to_string(),
            })?;
            return Ok(None);
        }
        self.frames += (whole / channels) as u64;
        Ok(Some(Block {
            samples: &self.buf[..whole],
            channels,
            sample_rate: self.info.sample_rate_hz,
        }))
    }
}
